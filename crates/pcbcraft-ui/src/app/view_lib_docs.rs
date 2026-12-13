//! Library documents: the Components, Symbols and Footprints of one library of this computer, shown
//! in the central area. The General tree opens them (`open_lib_view`); they live in the hidden Library Items
//! project, so a project never saves them. Each change writes the library's files (the edits are in
//! `lib_docs.rs`); the other documents and the active library reload from the files when they are next drawn
//! (`libraries_changed`). Also here: making a library the active one, and what happens to the documents when a
//! library is renamed or deleted (`retarget_lib_docs`).

use super::dialogs::DlgWin;
use super::dlg_lib_pick::{self, Done, FpPick, SymPick};
use super::dock::{split_frac_at, split_rects};
use super::fp_canvas;
use super::panel_comp_preview::{cached_meshes, paint_3d};
use super::sym_canvas;
use super::view_component::{paint_footprint, paint_none, paint_symbol_part};
use super::view_general::duplicate_component;
use super::view_part_types::{self, TplState};
use super::*;
use crate::history::Steps;
use crate::lib_docs as ld;
use crate::lib_edit;
use crate::library::{LibComponent, Library};
use crate::model::{builtin_footprint, builtin_symbol, Document, FootprintDef, LibDocRef, LibView, Project, SymbolDef};
use crate::part_types;
use crate::project::store_ops::LIB_ITEMS_PROJECT;
use crate::project::{lookup, projlib_ops};
use crate::ui_kit::table::{cell_combo, cell_text, cell_ui, text_table, Col, ColumnDef, ListOrder, SavedColumns, SortVal, Table, TextOpts, TABLE_ROW_H};
use crate::ui_kit::{self, pal};
use eframe::egui::{pos2, vec2, Painter, Rect};

/// Share of the width the list takes on the left of a library document, until the bar between the two is dragged.
const LIST_SHARE: f32 = 0.4;
/// Room between the list and the editor, where the bar that moves their boundary sits.
const BAR_GAP: f32 = 16.0;
/// Margin between the document and the edge of its area, on every side.
const DOC_MARGIN: i8 = 14;
/// Room the right column keeps from its right edge (its fields and scroll bar do not touch it).
const RIGHT_INSET: f32 = 10.0;
/// Room between the toolbar and the search box, and between the editor's sections.
pub(super) const SECTION_GAP: f32 = 14.0;
/// Room between a section's title and what it holds.
const TITLE_GAP: f32 = 6.0;
/// Width of the text fields of an editor's properties (after the label column of `prop_row`).
const FIELD_W: f32 = 200.0;
/// Height of the count line under a list, and the room above it.
pub(super) const FOOT_H: f32 = 22.0;
pub(super) const FOOT_GAP: f32 = 6.0;
/// Button labels that share one width in a toolbar.
const BUTTONS: &[&str] = &["New", "Duplicate", "Delete", "Save"];

/// What one library document keeps between frames. The library is read from its files when it is needed;
/// `orig` is the name the selected entry has in the library, and the `comp`/`sym`/`fp` drafts are copies that
/// Save writes back.
#[derive(Default)]
pub(super) struct LibDocState {
    lib: Option<Library>,
    search: String,
    sel: Option<String>,
    orig: Option<String>,
    comp: Option<LibComponent>,
    sym: Option<SymbolDef>,
    fp: Option<FootprintDef>,
    /// The component as it is stored, when the draft was picked or saved: a draft equal to it follows the library.
    saved: Option<LibComponent>,
    /// The Templates document's own state (`view_part_types`).
    tpl: TplState,
    /// The footprint picked in the component's footprint list, shown in its previews (None: the default one).
    map_fp: Option<String>,
    /// The variant picked in the component's symbol list, shown in its previews (None: the default variant).
    shown_alt: Option<u8>,
    /// The template a Type pick waits to apply: the confirmation asks first when the component has values.
    type_ask: Option<String>,
    /// Screenshot run: dialogs are drawn inside the window instead of in windows of their own.
    shot: bool,
    /// The tab under a component's previews: 0 = Parameters, 1 = Pin Map.
    comp_tab: usize,
    /// The parameter an Edit is changing (its name before the edit), while the Name and Value fields hold it.
    param_edit: Option<String>,
    /// The purchase link picked in the component's links table.
    buy_sel: Option<usize>,
    /// The part of a multi-part symbol shown in the component's symbol preview: Some(0) = All (the single-part view),
    /// Some(k) = part k; None (none picked yet) = All too (`dlg_lib_pick::preview_part`).
    sym_part: Option<u8>,
    /// The Select Symbol dialog of the component editor, while it is open.
    sym_pick: Option<SymPick>,
    /// The Add Footprint dialog of the component editor, while it is open.
    fp_pick: Option<FpPick>,
    param_sel: Option<usize>,
    new_key: String,
    new_val: String,
    msg: Option<String>,
    /// The undo steps of this document (see `LibSnap`); Edit > Undo and Ctrl/Cmd+Z step them.
    steps: Steps<LibSnap>,
}

/// What a library document's undo steps keep: the library's entries and the drafts being edited (a symbol's
/// and footprint's canvas edits, and the properties, parameters, links and pin map of a component, are in the drafts).
/// The entry picked is kept too, so an undo brings back the entry it was on. Each step is one settled change.
#[derive(Clone)]
pub(super) struct LibSnap {
    items: Vec<LibComponent>,
    symbols: Vec<SymbolDef>,
    footprints: Vec<FootprintDef>,
    orig: Option<String>,
    comp: Option<LibComponent>,
    saved: Option<LibComponent>,
    sym: Option<SymbolDef>,
    fp: Option<FootprintDef>,
}

/// The state of a library document that its undo steps keep.
fn lib_snap(st: &LibDocState, lib: &Library) -> LibSnap {
    LibSnap {
        items: lib.items.clone(),
        symbols: lib.symbols.clone(),
        footprints: lib.footprints.clone(),
        orig: st.orig.clone(),
        comp: st.comp.clone(),
        saved: st.saved.clone(),
        sym: st.sym.clone(),
        fp: st.fp.clone(),
    }
}

/// Whether the library and drafts still hold what `b` holds (the entry picked does not count: picking is no step).
fn lib_same(b: &LibSnap, st: &LibDocState, lib: &Library) -> bool {
    b.items == lib.items
        && b.symbols == lib.symbols
        && b.footprints == lib.footprints
        && b.comp == st.comp
        && b.saved == st.saved
        && b.sym == st.sym
        && b.fp == st.fp
}

/// Puts a state of the document back: the drafts, the entry picked, and the library's files (written at once, as
/// every change of a library document is).
fn apply_lib_snap(st: &mut LibDocState, lib: &mut Library, s: LibSnap) {
    lib.items = s.items;
    lib.symbols = s.symbols;
    lib.footprints = s.footprints;
    st.sel = s.orig.clone();
    st.orig = s.orig;
    st.comp = s.comp;
    st.saved = s.saved;
    st.sym = s.sym;
    st.fp = s.fp;
    if let Err(e) = lib.save() {
        st.msg = Some(e);
    }
}

/// Makes the changes made so far one step (a change in progress, while a field has the keyboard or the pointer
/// is held, is not). Called before the entry picked changes, so the old entry's edits are not lost.
fn settle_lib(st: &mut LibDocState, lib: &Library) {
    let mut steps = std::mem::take(&mut st.steps);
    let same = steps.base().is_none_or(|b| lib_same(b, st, lib));
    steps.observe(same, true, || lib_snap(st, lib));
    st.steps = steps;
}

/// One undo (`redo` false) or redo of a library document: the change in progress is made a step first. Returns
/// false when there is no step.
fn lib_step(st: &mut LibDocState, lib: &mut Library, redo: bool) -> bool {
    let mut steps = std::mem::take(&mut st.steps);
    let same = steps.base().is_none_or(|b| lib_same(b, st, lib));
    steps.settle(same, || lib_snap(st, lib));
    let cur = lib_snap(st, lib);
    let step = if redo { steps.redo(cur) } else { steps.undo(cur) };
    let done = step.is_some();
    if let Some(s) = step {
        apply_lib_snap(st, lib, s);
    }
    st.steps = steps;
    done
}

/// Looks at the library document after a frame: a change that has settled (`idle`) becomes one undo step.
fn observe_lib(st: &mut LibDocState, lib: &Library, idle: bool) {
    let mut steps = std::mem::take(&mut st.steps);
    let same = steps.base().is_none_or(|b| lib_same(b, st, lib));
    steps.observe(same, idle, || lib_snap(st, lib));
    st.steps = steps;
}

/// The title of a library document: "Library <Name>: Components" (also its tab label).
pub(super) fn lib_doc_name(library: &str, view: LibView) -> String {
    format!("Library {library}: {}", view.label())
}

/// The title of a project library document: "Project Library: Components".
pub(super) fn project_lib_doc_name(view: LibView) -> String {
    format!("Project Library: {}", view.label())
}

/// Whether a list entry matches the search text (name or description, case ignored).
pub(super) fn hit(q: &str, name: &str, desc: &str) -> bool {
    let q = q.trim().to_ascii_lowercase();
    q.is_empty() || name.to_ascii_lowercase().contains(&q) || desc.to_ascii_lowercase().contains(&q)
}

/// Makes `name` the selected entry of the view: the drafts become copies of the stored entry.
fn pick(st: &mut LibDocState, lib: &Library, view: LibView, name: &str) {
    settle_lib(st, lib);
    pick_entry(st, lib, view, name);
    // Picking an entry is no step: the history starts from the entry picked.
    let now = lib_snap(st, lib);
    st.steps.rebase(now);
}

fn pick_entry(st: &mut LibDocState, lib: &Library, view: LibView, name: &str) {
    st.sel = Some(name.to_string());
    st.orig = Some(name.to_string());
    st.msg = None;
    st.map_fp = None;
    st.shown_alt = None;
    st.type_ask = None;
    st.param_edit = None;
    st.buy_sel = None;
    st.comp = lib.component(name).cloned().filter(|_| view == LibView::Components);
    st.saved = st.comp.clone();
    st.sym = lib.symbols.iter().find(|s| s.name == name).cloned().filter(|_| view == LibView::Symbols);
    st.fp = lib.footprints.iter().find(|f| f.name == name).cloned().filter(|_| view == LibView::Footprints);
    st.sym_pick = None;
    st.fp_pick = None;
}

/// Forgets the selection and the drafts (after a delete).
fn clear_sel(st: &mut LibDocState) {
    st.sel = None;
    st.orig = None;
    st.comp = None;
    st.saved = None;
    st.sym = None;
    st.fp = None;
    st.map_fp = None;
    st.shown_alt = None;
    st.type_ask = None;
    st.param_edit = None;
    st.buy_sel = None;
    st.sym_pick = None;
    st.fp_pick = None;
}

/// The two columns of a library document, filling the view below its toolbar: the list on the left, the selected
/// entry's editor on the right, and a bar between them that the person drags. The list's share is kept in the UI
/// memory per document kind. Each column is drawn by its own call (`left`, `right`); `end` takes the room and
/// handles the bar.
struct Split {
    area: Rect,
    left: Rect,
    right: Rect,
    key: egui::Id,
}

impl Split {
    fn begin(ui: &mut egui::Ui, view: &str) -> Split {
        let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), ui.available_height().max(160.0)));
        let key = egui::Id::new(("libdoc_split", view));
        let share = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(LIST_SHARE);
        let [left, right] = split_rects(area, true, share, BAR_GAP);
        Split { area, left, right, key }
    }

    fn left<R>(&self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
        column(ui, self.left, add)
    }

    fn right<R>(&self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
        let r = Rect::from_min_max(self.right.min, pos2(self.right.max.x - RIGHT_INSET, self.right.max.y));
        column(ui, r, add)
    }

    fn end(self, ui: &mut egui::Ui) {
        let bar = Rect::from_min_max(pos2(self.left.max.x, self.area.min.y), pos2(self.right.min.x, self.area.max.y));
        let resp = ui.interact(bar, self.key.with("bar"), egui::Sense::drag());
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if resp.dragged() {
            if let Some(p) = resp.interact_pointer_pos() {
                let share = split_frac_at(self.area, true, p, BAR_GAP);
                ui.data_mut(|d| d.insert_temp(self.key, share));
            }
        }
        let col = if resp.hovered() || resp.dragged() { pal::ACCENT } else { pal::PANEL_LINE };
        let mid = bar.center();
        ui.painter()
            .line_segment([pos2(mid.x, self.area.min.y), pos2(mid.x, self.area.max.y)], egui::Stroke::new(1.0_f32, col));
        ui.painter().rect_filled(Rect::from_center_size(mid, vec2(3.0, 40.0)), 1.5, col);
        ui.allocate_rect(self.area, egui::Sense::hover());
    }
}

/// Runs `add` in the column `r` of the view (clipped to it).
fn column<R>(ui: &mut egui::Ui, r: Rect, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(r), |ui| {
        ui.set_clip_rect(r.intersect(ui.clip_rect()));
        add(ui)
    })
    .inner
}

/// Height of the name written under a preview box.
const THUMB_LABEL_H: f32 = 16.0;
/// Height of the strip above the previews: the part tabs of the symbol, the footprint menu above the others.
const PICK_H: f32 = 24.0;
/// The most part tabs; a symbol with more parts gets a drop-down list instead.
const PART_TABS_MAX: u8 = 4;

/// Lays out an editor's properties at the left of the room, with a preview row `row_w` wide at its top right
/// (`row_h` tall, its name under it). `props` gets the room left of the row. Returns the rectangle of the row for
/// `thumb` to paint into; the cursor is left below the properties or the row, whichever is taller.
/// Lays out an editor's properties and a preview row in the normal layout flow, so whatever follows goes below
/// both. Beside the properties when both fit (the properties at the left, the row at the top right); otherwise
/// the row goes at the top right and the properties under it. `body` gets `None` for the properties and
/// `Some(rect)` for the row, whose box `row_w` x `row_h` is reserved in the layout before it is called.
fn beside_row(ui: &mut egui::Ui, row_w: f32, row_h: f32, mut body: impl FnMut(&mut egui::Ui, Option<Rect>)) {
    /// Width the properties grid needs (label column and a field).
    const PROPS_W: f32 = 340.0;
    const GAP: f32 = 16.0;
    let avail = ui.available_width();
    let row_w = row_w.min(avail);
    // The row's box is reserved first (exactly row_w x row_h), then drawn into through a detached child, which
    // leaves the layout cursor where the reservation put it.
    let draw_row = |ui: &mut egui::Ui, body: &mut dyn FnMut(&mut egui::Ui, Option<Rect>)| {
        let (r, _) = ui.allocate_exact_size(vec2(row_w, row_h), egui::Sense::hover());
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
        body(&mut child, Some(r));
    };
    if avail >= PROPS_W + row_w + GAP {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(avail - row_w - GAP);
                body(ui, None);
            });
            draw_row(ui, &mut body);
        });
    } else {
        ui.horizontal(|ui| {
            ui.add_space((avail - row_w).max(0.0));
            draw_row(ui, &mut body);
        });
        ui.add_space(6.0);
        body(ui, None);
    }
}

/// `beside_row` for a row that is only painted into (the box is returned for `thumb`).
fn props_beside(ui: &mut egui::Ui, row_w: f32, row_h: f32, props: impl FnOnce(&mut egui::Ui)) -> Rect {
    let mut props = Some(props);
    let mut row = Rect::NOTHING;
    beside_row(ui, row_w, row_h, |ui, slot| match slot {
        None => {
            if let Some(p) = props.take() {
                p(ui);
            }
        }
        Some(r) => row = r,
    });
    row
}

/// Paints a preview into `r` (a box of the row from `props_beside`), with its name under it.
fn thumb(ui: &mut egui::Ui, r: Rect, name: &str, paint: impl FnOnce(&Painter, Rect)) {
    let p = ui.painter_at(r);
    paint(&p, r);
    ui.painter().text(
        pos2(r.center().x, r.max.y + 2.0),
        egui::Align2::CENTER_TOP,
        name,
        egui::FontId::proportional(11.0),
        pal::WEAK,
    );
}

/// Shows a list table of `rows` (each one row of cell texts), filling the height left in `ui`. Returns the index of
/// a row picked this frame.
/// The columns of a list, every one shown at first (the person chooses). The id is the title in lower case
/// with `_` for the spaces ("Pad Count" -> "pad_count"), so it stays the same whatever the title's case; a
/// state saved under the old ids (the titles) is carried over by `ColumnSet::sync`.
fn list_defs(cols: &[Col]) -> Vec<ColumnDef> {
    cols.iter()
        .map(|c| ColumnDef::new(c.title.to_lowercase().replace(' ', "_"), c.title, true, 150.0))
        .collect()
}

fn list_table(ui: &mut egui::Ui, id: &str, cols: &[Col], rows: &[Vec<String>], sel: Option<usize>, count: &str, msg: Option<&str>) -> Option<usize> {
    let mut s = sel;
    let h = (ui.available_height() - FOOT_H - FOOT_GAP).max(120.0);
    let changed = text_table(ui, id, &list_defs(cols), rows, &mut s, TextOpts::filling(h), &mut |_, _| {});
    list_footer(ui, msg, count);
    if changed {
        s
    } else {
        None
    }
}

/// Draws the document of `view` of library `lib`; returns true when the library was written.
fn draw_lib_doc(ui: &mut egui::Ui, st: &mut LibDocState, lib: &mut Library, view: LibView) -> bool {
    if let Some(e) = lib.last_error.clone() {
        ui.colored_label(egui::Color32::from_rgb(0xf0, 0x70, 0x60), e);
        return false;
    }
    egui::Frame::default()
        .inner_margin(egui::Margin::same(DOC_MARGIN))
        .show(ui, |ui| match view {
            LibView::Components => components_view(ui, st, lib),
            LibView::Symbols => symbols_view(ui, st, lib),
            LibView::Footprints => footprints_view(ui, st, lib),
            LibView::Templates => view_part_types::templates_view(ui, &mut st.tpl, lib),
        })
        .inner
}

/// The count under a document's list: "114 symbols", or "12 of 114 symbols" while the search filters the list.
/// `noun` is the singular; the plural adds an s.
pub(super) fn count_text(noun: &str, shown: usize, total: usize, searching: bool) -> String {
    let word = if total == 1 { noun.to_string() } else { format!("{noun}s") };
    if searching {
        format!("{shown} of {total} {word}")
    } else {
        format!("{total} {word}")
    }
}

/// The line under a list: the message of the last action (left, cut short when long) and the count (right, grey).
pub(super) fn list_footer(ui: &mut egui::Ui, msg: Option<&str>, count: &str) {
    ui.add_space(FOOT_GAP);
    ui.horizontal(|ui| {
        if let Some(m) = msg {
            ui.add(egui::Label::new(egui::RichText::new(m).color(pal::WEAK)).truncate());
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new(count).color(pal::WEAK));
        });
    });
}

/// The search box above a list (magnifier icon, as in the Components panel), and the room under it.
fn search_box(ui: &mut egui::Ui, text: &mut String) {
    ui_kit::search_field(ui, text, "Search");
    ui.add_space(8.0);
}

/// A list filtered by the search text, as (name, cells).
fn filtered(st: &LibDocState, rows: Vec<(String, String, Vec<String>)>) -> Vec<(String, Vec<String>)> {
    rows.into_iter()
        .filter(|(n, d, _)| hit(&st.search, n, d))
        .map(|(n, _, cells)| (n, cells))
        .collect()
}

/// The Components document: the table of components, then the selected one in the editor.
fn components_view(ui: &mut egui::Ui, st: &mut LibDocState, lib: &mut Library) -> bool {
    let mut wrote = false;
    // A draft that is still the stored component follows the library: a template change may have rewritten it.
    if let (Some(o), Some(c), Some(saved)) = (st.orig.clone(), st.comp.clone(), st.saved.clone()) {
        if c == saved {
            if let Some(fresh) = lib.component(&o).cloned().filter(|f| *f != c) {
                st.saved = Some(fresh.clone());
                st.comp = Some(fresh);
            }
        }
    }
    let dirty = match &st.orig {
        Some(o) => st.comp.as_ref().is_some_and(|c| lib.component(o) != Some(c)),
        None => false,
    };
    let has_sel = st.orig.is_some();
    let mut act: Option<&str> = None;
    ui.horizontal(|ui| {
        if ui_kit::fit_button(ui, "New", BUTTONS).clicked() {
            act = Some("new");
        }
        if ui_kit::fit_button_enabled(ui, has_sel, "Duplicate", BUTTONS).clicked() {
            act = Some("dup");
        }
        if ui_kit::fit_button_enabled(ui, has_sel, "Delete", BUTTONS).clicked() {
            act = Some("del");
        }
        if ui_kit::fit_button_enabled(ui, dirty, "Save", BUTTONS).clicked() {
            act = Some("save");
        }
        if dirty {
            ui.weak("changed, not saved");
        }
    });
    match act {
        Some("new") => match ld::new_component(lib) {
            Ok(n) => {
                pick(st, lib, LibView::Components, &n);
                wrote = true;
            }
            Err(e) => st.msg = Some(e),
        },
        Some("dup") => {
            if let Some(i) = st.orig.as_deref().and_then(|o| lib.find(o)) {
                match duplicate_component(lib, i) {
                    Ok(n) => {
                        pick(st, lib, LibView::Components, &n);
                        st.msg = Some(format!("Copied to '{n}'"));
                        wrote = true;
                    }
                    Err(e) => st.msg = Some(e),
                }
            }
        }
        Some("del") => {
            if let Some(i) = st.orig.as_deref().and_then(|o| lib.find(o)) {
                match lib.remove(i) {
                    Ok(c) => {
                        clear_sel(st);
                        st.msg = Some(format!("Deleted '{}'", c.name));
                        wrote = true;
                    }
                    Err(e) => st.msg = Some(e),
                }
            }
        }
        Some("save") => {
            if let Some(c) = st.comp.clone() {
                match ld::save_component(lib, st.orig.clone().as_deref(), c) {
                    Ok(n) => {
                        st.msg = Some(format!("Saved '{n}' to the library"));
                        st.saved = lib.component(&n).cloned();
                        st.orig = Some(n.clone());
                        st.sel = Some(n);
                        wrote = true;
                    }
                    Err(e) => st.msg = Some(e),
                }
            }
        }
        _ => {}
    }

    ui.add_space(SECTION_GAP);
    let rows: Vec<(String, String, Vec<String>)> = lib
        .items
        .iter()
        .map(|c| {
            let cells = vec![
                c.name.clone(),
                c.component_type.clone(),
                c.description.clone(),
                c.symbol.clone().unwrap_or_else(|| "-".into()),
                c.footprints.join(", "),
            ];
            (c.name.clone(), c.description.clone(), cells)
        })
        .collect();
    let searching = !st.search.trim().is_empty();
    let rows = filtered(st, rows);
    let count = count_text("component", rows.len(), lib.items.len(), searching);
    let msg = st.msg.clone();
    let cols = [
        Col::new("Name", 0.0).min(120.0),
        Col::new("Type", 0.0).min(80.0),
        Col::new("Description", 0.0).min(150.0),
        Col::new("Symbol", 0.0).min(100.0),
        Col::new("Footprint", 0.0).min(120.0),
    ];
    let idx = st.sel.as_ref().and_then(|s| rows.iter().position(|(n, _)| n == s));
    let split = Split::begin(ui, "components");
    let picked = split.left(ui, |ui| {
        search_box(ui, &mut st.search);
        list_table(
            ui,
            "libdoc_comp_list",
            &cols,
            &rows.iter().map(|(_, c)| c.clone()).collect::<Vec<_>>(),
            idx,
            &count,
            msg.as_deref(),
        )
    });
    if let Some(i) = picked {
        let name = rows[i].0.clone();
        pick(st, lib, LibView::Components, &name);
    }
    split.right(ui, |ui| match st.comp.take() {
        Some(mut c) => {
            component_editor(ui, st, &mut c, lib);
            st.comp = Some(c);
        }
        None => {
            ui.weak("Select a component to edit it.");
        }
    });
    split.end(ui);
    wrote
}

/// Runs `add` in a strip `r` of the preview row (a child layout, so its widgets take clicks).
fn in_strip<R>(ui: &mut egui::Ui, r: Rect, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(r), |ui| {
        ui.set_clip_rect(r.intersect(ui.clip_rect()));
        add(ui)
    })
    .inner
}

/// Width of every button of the component editor (Add, Remove, Edit, Apply, Cancel, Auto, Open and the Add menu):
/// the longest of their labels fits in it.
const EDIT_BTN_W: f32 = 72.0;
/// Width of the Default column of a list table (its radio button).
const DEFAULT_COL_W: f32 = 72.0;
/// Least width of a list table: its name column and the Default column. The two buttons above it fit side by side.
const LIST_TABLE_MIN_W: f32 = 2.0 * EDIT_BTN_W + 8.0;
/// Least height of a list table: its header and four rows (rows past the items are empty and striped).
const LIST_TABLE_MIN_H: f32 = 5.0 * TABLE_ROW_H + 6.0;
/// Height of the top row of a component's editor when the fields and the two lists share it.
const TOP_ROW_H: f32 = 236.0;
/// Height of the fields when the lists go under them (narrow editor).
const FIELDS_H: f32 = 180.0;
/// Height of the two lists when they sit under the fields (narrow editor).
const LIST_ROW_H: f32 = 176.0;
/// Room between the columns of a component's editor, and between its preview boxes.
const COMP_GAP: f32 = 12.0;
/// Height of the preview boxes of a component (their names come under them, the part tabs above the first).
const COMP_THUMB_H: f32 = 110.0;
/// Room for the label of the fields of a component.
const FIELD_LABEL_W: f32 = 84.0;
/// The least height of the tabs under the previews, and of the previews' boxes.
const TABS_MIN_H: f32 = 150.0;
const THUMB_MIN_H: f32 = 80.0;
/// Height of the tab strip (Parameters, Pin Map) above the tabs' area.
const STRIP_H: f32 = 24.0;
/// Height of the bar between the Parameters and the Purchase links tables.
const PARAM_SPLIT_H: f32 = 8.0;
/// Colour of what needs a look in a pin map: unmapped pins and unused pads.
pub(super) const WARN_COL: egui::Color32 = egui::Color32::from_rgb(0xe8, 0xa8, 0x48);

/// A field of a component's editor: its label (right-aligned in `FIELD_LABEL_W`) and the field.
fn field_row<R>(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(FIELD_LABEL_W, 22.0), egui::Sense::hover());
        ui.painter().text(
            r.right_center() - vec2(6.0, 0.0),
            egui::Align2::RIGHT_CENTER,
            label,
            egui::FontId::proportional(13.0),
            pal::TEXT,
        );
        add(ui)
    })
    .inner
}

/// The editor of one component: its fields, its symbols and footprints (the lists choose the ones shown below),
/// the three previews, and under them two tabs: the parameters with the purchase links, and the pin map of the shown
/// symbol on the shown footprint.
fn component_editor(ui: &mut egui::Ui, st: &mut LibDocState, c: &mut LibComponent, lib: &Library) {
    // The height of the whole editor, from its top down to the bottom of its column.
    let room = ui.max_rect().max.y - ui.cursor().min.y;
    // The height of the tabs area (the splitter above the tabs sets it; kept in the egui memory).
    let tabs_key = egui::Id::new("libdoc_comp_tabs_h");
    // The templates of this library: a component's Type is one of them.
    let types = part_types::lib_types(lib);
    // The symbol is the component's one; its variant shown is the one picked in the symbol's list (else the default
    // variant). The footprint shown: the one picked in the footprint list, else the default.
    let shown_sym = c.symbol.clone();
    let shown_fp = st.map_fp.clone().filter(|f| c.footprints.contains(f)).or_else(|| c.footprints.first().cloned());
    let sym_def = shown_sym.as_deref().and_then(|s| lib.symbols.iter().find(|d| d.name == s));
    let fp_def = shown_fp.as_deref().and_then(|f| lib.footprints.iter().find(|d| d.name == f));

    // The width of the editor is taken once, before any column is laid out: every row below is sized from it.
    // Wide: the fields take half of the row and the two lists a quarter each, so the fields are as wide as the lists together.
    // Narrower: the fields take the row, and the two lists half of it each, under the fields.
    let avail = ui.available_width();
    let wide = avail >= 4.0 * LIST_TABLE_MIN_W + 3.0 * COMP_GAP;
    let (fields_w, list_w) = if wide {
        let fields_w = (avail - COMP_GAP) / 2.0;
        (fields_w, (fields_w - COMP_GAP) / 2.0)
    } else {
        (avail, (avail - COMP_GAP) / 2.0)
    };
    let top_h = if wide { TOP_ROW_H } else { FIELDS_H + COMP_GAP + LIST_ROW_H };
    let top = Rect::from_min_size(ui.cursor().min, vec2(avail, top_h));
    let fields_r = Rect::from_min_size(top.min, vec2(fields_w, if wide { TOP_ROW_H } else { FIELDS_H }));
    let lists_y = if wide { top.min.y } else { top.min.y + FIELDS_H + COMP_GAP };
    let lists_h = if wide { TOP_ROW_H } else { LIST_ROW_H };
    let syms_x = if wide { top.min.x + fields_w + COMP_GAP } else { top.min.x };
    let syms_r = Rect::from_min_size(pos2(syms_x, lists_y), vec2(list_w, lists_h));
    let fps_r = Rect::from_min_size(pos2(syms_r.max.x + COMP_GAP, lists_y), vec2(list_w, lists_h));
    let mut type_pick: Option<String> = None;
    column(ui, fields_r, |ui| {
        let field_w = (fields_w - FIELD_LABEL_W - 8.0).max(80.0);
        ui.label(ui_kit::bold_text("Component"));
        ui.add_space(TITLE_GAP);
        field_row(ui, "Name", |ui| ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(field_w)));
        field_row(ui, "Description", |ui| {
            ui.add(egui::TextEdit::singleline(&mut c.description).desired_width(field_w))
        });
        field_row(ui, "Type", |ui| type_pick = super::part_type_ui::part_type_combo(ui, c, &types));
        field_row(ui, "Value", |ui| ui.add(egui::TextEdit::singleline(&mut c.value).desired_width(field_w)));
        ui.add_space(4.0);
        ui.checkbox(&mut c.net_tie, "Net-tie")
            .on_hover_text("Its pins may sit on different nets without an ERC error");
        ui.checkbox(&mut c.gate_swap, "Gate swap")
            .on_hover_text("Identical gates may exchange their pins");
    });
    if let Some(name) = type_pick {
        pick_type(st, c, &types, &name);
    }
    type_dialog(ui, st, c, &types);
    column(ui, syms_r, |ui| ui.push_id("libdoc_comp_symbols", |ui| symbol_list_column(ui, st, c, lib)));
    column(ui, fps_r, |ui| ui.push_id("libdoc_comp_footprints", |ui| footprint_list_column(ui, st, c, lib)));
    ui.allocate_rect(top, egui::Sense::hover());

    // Row 2: the three previews of the shown symbol, footprint and its 3D model, equal boxes side by side. Their height
    // is the room left under the top row by the splitter and the tabs (`tabs_h`, set by the splitter), never less than
    // THUMB_MIN_H. Every row is laid out in the flow below the one above, so no two of them can overlap.
    ui.add_space(SECTION_GAP);
    let meshes = fp_def.map(|d| cached_meshes(ui, lib.file().parent().map(|p| p.to_path_buf()), None, d, 0));
    let w = avail;
    let thumb_w = ((w - 2.0 * COMP_GAP) / 3.0).max(60.0);
    // The variant shown: the one picked in the symbol's list, else the component's default.
    let alts = sym_def.map_or(1, |s| s.alt_count());
    let alt = if alts > 1 { st.shown_alt.unwrap_or(c.symbol_alt).min(alts - 1) } else { 0 };
    let extra = PICK_H + THUMB_LABEL_H;
    let fixed = top_h + 2.0 * SECTION_GAP + STRIP_H + TITLE_GAP;
    let tabs_lo = TABS_MIN_H;
    let tabs_hi = (room - fixed - extra - THUMB_MIN_H).max(tabs_lo);
    let tabs_h = ui
        .data(|d| d.get_temp::<f32>(tabs_key))
        .unwrap_or(room - fixed - extra - COMP_THUMB_H)
        .clamp(tabs_lo, tabs_hi);
    let box_h = (room - fixed - extra - tabs_h).max(THUMB_MIN_H);
    let (row, _) = ui.allocate_exact_size(vec2(w, extra + box_h), egui::Sense::hover());
    let top = row.min.y + PICK_H;
    let box_at = |i: usize| Rect::from_min_size(pos2(row.min.x + i as f32 * (thumb_w + COMP_GAP), top), vec2(thumb_w, box_h));
    // The symbol's part: a tab per part of the variant (a drop-down past PART_TABS_MAX), above its box.
    let parts = sym_def.map_or(1, |s| s.alt_def(alt).parts_count());
    let part = dlg_lib_pick::preview_part(st.sym_part, parts);
    let mut sym_name = "Symbol".to_string();
    if parts > 1 {
        let shown = if part == 0 {
            "All".to_string()
        } else {
            format!("Part {}", crate::model::part_letter(part))
        };
        sym_name = format!("Symbol {}", if part == 0 { "All".to_string() } else { crate::model::part_letter(part) });
        let strip = Rect::from_min_size(row.min, vec2(thumb_w, PICK_H));
        in_strip(ui, strip, |ui| {
            if parts <= PART_TABS_MAX {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(part == 0, "All")
                        .on_hover_text("All parts together (single-part view)")
                        .clicked()
                    {
                        st.sym_part = Some(0);
                    }
                    for k in 1..=parts {
                        if ui
                            .selectable_label(part == k, crate::model::part_letter(k))
                            .on_hover_text(format!("Part {}", crate::model::part_letter(k)))
                            .clicked()
                        {
                            st.sym_part = Some(k);
                        }
                    }
                });
            } else {
                crate::ui_kit::combo(ui, "libdoc_comp_part", shown, crate::ui_kit::ComboW::Medium, |ui| {
                    let mut chosen = part;
                    ui.selectable_value(&mut chosen, 0, "All");
                    for k in 1..=parts {
                        ui.selectable_value(&mut chosen, k, format!("Part {}", crate::model::part_letter(k)));
                    }
                    if chosen != part {
                        st.sym_part = Some(chosen);
                        ui.close_menu();
                    }
                });
            }
        });
    }
    thumb(ui, box_at(0), &sym_name, |p, r| match sym_def {
        Some(s) => paint_symbol_part(p, r, s, alt, part),
        None => paint_none(p, r, "No symbol"),
    });
    thumb(ui, box_at(1), "Footprint", |p, r| match fp_def {
        Some(d) => paint_footprint(p, r, d),
        None => paint_none(p, r, "No footprint"),
    });
    thumb(ui, box_at(2), "3D", |p, r| match (fp_def, &meshes) {
        (Some(d), Some(m)) if !m.is_empty() => paint_3d(p, r, d, m),
        _ => paint_none(p, r, "No 3D model"),
    });

    // The strips above the boxes are child layouts placed inside the row: each puts the cursor back under itself,
    // so it goes under the whole row again before the splitter and the tabs (they would cover the previews).
    ui.advance_cursor_after_rect(row);
    // The splitter between the previews and the tabs: dragged, it sets the height of the tabs.
    let dy = hsplit(ui, w, SECTION_GAP);
    if dy != 0.0 {
        ui.data_mut(|d| d.insert_temp(tabs_key, (tabs_h - dy).clamp(tabs_lo, tabs_hi)));
    }

    // Row 3: the two tabs and their area, the rest of the editor down to its bottom.
    ui_kit::dock_tabs(ui, &["Parameters", "Pin Map"], &mut st.comp_tab);
    ui.add_space(TITLE_GAP);
    let column_r = ui.max_rect();
    let tabs_r = Rect::from_min_max(
        pos2(column_r.min.x, ui.cursor().min.y),
        pos2(column_r.max.x, column_r.max.y.max(ui.cursor().min.y)),
    );
    let h = tabs_r.height();
    column(ui, tabs_r, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("libdoc_comp_tab_scroll")
            .max_height(h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if st.comp_tab == 0 {
                    params_tab(ui, st, c, &types, h);
                } else {
                    pins_tab(ui, st, c, lib, shown_sym.as_deref(), shown_fp.as_deref());
                }
            });
    });
    ui.allocate_rect(tabs_r, egui::Sense::hover());
}

/// A bar that is dragged up or down between two rows (styled as the stack-up's splitters): `height` tall, the
/// line across the width with a grip in its middle. Returns the vertical movement of the drag this frame.
fn hsplit(ui: &mut egui::Ui, width: f32, height: f32) -> f32 {
    let (r, resp) = ui.allocate_exact_size(vec2(width, height), egui::Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    let col = if resp.hovered() || resp.dragged() { pal::ACCENT } else { pal::PANEL_LINE };
    ui.painter().line_segment([r.left_center(), r.right_center()], egui::Stroke::new(1.0_f32, col));
    ui.painter().rect_filled(Rect::from_center_size(r.center(), vec2(40.0, 3.0)), 1.5, col);
    if resp.dragged() {
        resp.drag_delta().y
    } else {
        0.0
    }
}

/// A radio button for the Default column of a list table, centred in its cell (`rect`); true when it was clicked.
fn default_radio(ui: &mut egui::Ui, rect: Rect, salt: impl std::hash::Hash, on: bool) -> bool {
    let mut cu = cell_ui(ui, rect);
    cu.add_space(((cu.available_width() - 18.0) / 2.0).max(0.0));
    cu.push_id(salt, |cu| cu.radio(on, "").clicked()).inner
}

/// The component's symbol: its name, with a Select… button that opens the Select Symbol dialog (the whole list of the
/// library, with the highlighted symbol's preview and variants). Under it the symbol's variants (its alternatives), one
/// row each: the Default radio sets the variant the component places; the row picked is the one shown in the previews.
/// Extra symbols of an older file are noted: saving drops them.
fn symbol_list_column(ui: &mut egui::Ui, st: &mut LibDocState, c: &mut LibComponent, lib: &Library) {
    ui.label(ui_kit::bold_text("Symbol"));
    ui.add_space(TITLE_GAP);
    let shown = c.symbol.clone().unwrap_or_else(|| "(none)".to_string());
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui_kit::bordered_button(ui, "Select…", EDIT_BTN_W).clicked() {
                st.sym_pick = Some(dlg_lib_pick::open_symbol(c));
            }
            ui.add(egui::Label::new(egui::RichText::new(shown).size(13.5)).truncate());
        });
    });
    let ctx = ui.ctx().clone();
    if let Some(Done::Symbol { choice, alt }) = dlg_lib_pick::symbol_dialog(&ctx, st.shot, &mut st.sym_pick, &lib.symbols) {
        dlg_lib_pick::apply_symbol(c, &choice, alt);
        // A new symbol shows All its parts and its own variant, as the list does.
        st.shown_alt = None;
        st.sym_part = Some(0);
    }
    let extra = lib_edit::extra_symbols(c);
    if extra > 0 {
        let noun = if extra == 1 { "symbol" } else { "symbols" };
        ui.colored_label(WARN_COL, format!("{extra} extra {noun} will be removed on save"));
    }
    ui.add_space(TITLE_GAP);
    let Some(sym) = c.symbol.as_deref().and_then(|s| lib.symbols.iter().find(|d| d.name == s)) else {
        ui.weak("A board-only part has no symbol.");
        return;
    };
    let names: Vec<String> = (0..sym.alt_count()).map(|i| sym.alt_name(i)).collect();
    let cur = st.shown_alt.unwrap_or(c.symbol_alt).min(names.len().saturating_sub(1) as u8);
    const VARIANTS: &str = "libdoc_comp_variants";
    let defs = [
        ColumnDef::new("variant", "Variant", true, 200.0),
        ColumnDef::new("default", "Default", true, DEFAULT_COL_W).locked(),
    ];
    let mut saved = SavedColumns::load(ui.ctx(), VARIANTS, &defs);
    let ids = saved.set.visible_ids(&defs);
    let view = ListOrder::new(ui.ctx(), VARIANTS, &ids, names.len(), &["variant"], |i, _| SortVal::Text(names[i].clone()));
    let mut sel = view.display(Some(cur as usize));
    let before = sel;
    let mut clicked: Option<usize> = None;
    let mut make_default: Option<u8> = None;
    let default_now = c.symbol_alt as usize;
    let h = ui.available_height().max(LIST_TABLE_MIN_H);
    let table = view.apply(Table::new(VARIANTS, &[]).height(h + 2.0).columns(&mut saved.set, &defs), &mut clicked);
    table.show(
        ui,
        names.len(),
        &mut sel,
        &mut |ui, row, k, rect, on| {
            let i = view.data(row);
            if ids[k] == "variant" {
                cell_text(ui, rect, &names[i], if on { egui::Color32::WHITE } else { pal::TEXT });
            } else if default_radio(ui, rect, ("libdoc_comp_variant_default", i), default_now == i) {
                make_default = Some(i as u8);
            }
        },
        &mut |_, _| {},
    );
    view.finish(ui.ctx(), VARIANTS, clicked);
    saved.end(ui);
    if sel != before {
        if let Some(row) = sel {
            st.shown_alt = Some(view.data(row) as u8);
        }
    }
    if let Some(i) = make_default {
        c.symbol_alt = i;
    }
}

/// The component's footprints: Add… opens the Add Footprint dialog (the whole library list; the footprints that fit the
/// symbol's pads are compatible, the others are shown with the reason, and cannot be added). Remove and a Default radio
/// on the right of each row (the first footprint is the default; picking another moves it first). A footprint in the list
/// that does not fit (the symbol changed since) is drawn orange, with the reason on hover. The footprint picked is shown
/// in the previews.
fn footprint_list_column(ui: &mut egui::Ui, st: &mut LibDocState, c: &mut LibComponent, lib: &Library) {
    enum Act {
        Remove,
    }
    ui.label(ui_kit::bold_text("Footprints"));
    ui.add_space(TITLE_GAP);
    // The symbol the pads must match: the variant the component places. A board-only part has none: any footprint fits.
    let variant = c
        .symbol
        .as_deref()
        .and_then(|s| lib.symbols.iter().find(|d| d.name == s))
        .map(|s| s.alt_def(c.symbol_alt.min(s.alt_count().saturating_sub(1))).into_owned());
    // The fit reads the pin maps of a copy, so the list can change the component while the check is kept.
    let pin_maps = c.clone();
    let check = |d: &FootprintDef| -> Result<(), String> {
        match &variant {
            None => Ok(()),
            Some(v) => lib_edit::footprint_matches(v, d, pin_maps.pin_map_for(&d.name)),
        }
    };
    // The reason each listed footprint does not fit (None: it fits).
    let reasons: Vec<Option<String>> = c
        .footprints
        .iter()
        .map(|f| match lib.footprint(f) {
            None => Some("not in the library".to_string()),
            Some(d) => check(&d).err(),
        })
        .collect();
    let mut act: Option<Act> = None;
    let data_sel = st.map_fp.as_ref().and_then(|f| c.footprints.iter().position(|x| x == f));
    ui.horizontal(|ui| {
        if ui_kit::bordered_button(ui, "Add…", EDIT_BTN_W).clicked() {
            st.fp_pick = Some(FpPick::open());
        }
        if ui_kit::bordered_button_enabled(ui, data_sel.is_some(), "Remove", EDIT_BTN_W).clicked() {
            act = Some(Act::Remove);
        }
    });
    ui.add_space(TITLE_GAP);
    const FPS: &str = "libdoc_comp_fps";
    let defs = [
        ColumnDef::new("footprint", "Footprint", true, 200.0),
        ColumnDef::new("default", "Default", true, DEFAULT_COL_W).locked(),
    ];
    let mut saved = SavedColumns::load(ui.ctx(), FPS, &defs);
    let ids = saved.set.visible_ids(&defs);
    let view = ListOrder::new(ui.ctx(), FPS, &ids, c.footprints.len(), &["footprint"], |i, _| {
        SortVal::Text(c.footprints[i].clone())
    });
    let mut sel = view.display(data_sel);
    let before = sel;
    let mut clicked: Option<usize> = None;
    let mut make_default: Option<usize> = None;
    let h = ui.available_height().max(LIST_TABLE_MIN_H);
    let table = view.apply(Table::new(FPS, &[]).height(h + 2.0).columns(&mut saved.set, &defs), &mut clicked);
    table.show(
        ui,
        c.footprints.len(),
        &mut sel,
        &mut |ui, row, k, rect, on| {
            let i = view.data(row);
            if ids[k] == "footprint" {
                let color = match (&reasons[i], on) {
                    (_, true) => egui::Color32::WHITE,
                    (Some(_), false) => WARN_COL,
                    (None, false) => pal::TEXT,
                };
                cell_text(ui, rect, &c.footprints[i], color);
                if let Some(why) = &reasons[i] {
                    ui.interact(rect, ui.id().with(("libdoc_comp_fp_why", i)), egui::Sense::hover())
                        .on_hover_text(why.as_str());
                }
            } else if default_radio(ui, rect, ("libdoc_comp_fp_default", i), i == 0) {
                make_default = Some(i);
            }
        },
        &mut |_, _| {},
    );
    view.finish(ui.ctx(), FPS, clicked);
    saved.end(ui);
    let data_sel = sel.map(|row| view.data(row));
    if sel != before {
        if let Some(i) = data_sel {
            st.map_fp = Some(c.footprints[i].clone());
        }
    }
    if let Some(i) = make_default {
        let _ = lib_edit::make_default_footprint(c, i);
    }
    // The Add Footprint dialog: its OK adds the footprint picked and shows it in the previews.
    let ctx = ui.ctx().clone();
    let listed = c.footprints.clone();
    let lib_dir = lib.file().parent().map(|p| p.to_path_buf());
    if let Some(Done::Footprint(name)) = dlg_lib_pick::footprint_dialog(&ctx, st.shot, &mut st.fp_pick, &lib.footprints, &listed, &check, lib_dir) {
        if let Some(d) = lib.footprints.iter().find(|d| d.name == name) {
            let fit = check(d);
            if dlg_lib_pick::add_footprint_checked(c, &name, fit).is_ok() {
                st.map_fp = Some(name);
            }
        }
    }
    if let Some(Act::Remove) = act {
        if let Some(i) = data_sel {
            let _ = lib_edit::remove_footprint(c, i);
        }
        st.map_fp = None;
    }
}

/// A Type pick (`name`, "" for untyped; see `part_type_ui`). Untyped deletes nothing and applies at once. A template
/// applies at once too, unless the component has values: then `type_dialog` asks first.
fn pick_type(st: &mut LibDocState, c: &mut LibComponent, types: &[part_types::PartType], name: &str) {
    if name.is_empty() {
        part_types::switch_part_type(c, None);
    } else if let Some(t) = part_types::find(types, name) {
        if part_types::has_filled_params(c) {
            st.type_ask = Some(t.name.clone());
        } else {
            part_types::switch_part_type(c, Some(t));
        }
    }
}

/// The confirmation of a Type pick that would delete parameters: "Apply template X? Parameters not in X will be
/// deleted: a, b." Apply switches the template (`part_types::switch_part_type`); Cancel, Escape or the close
/// button change nothing.
fn type_dialog(ui: &mut egui::Ui, st: &mut LibDocState, c: &mut LibComponent, types: &[part_types::PartType]) {
    let Some(name) = st.type_ask.clone() else { return };
    let Some(t) = part_types::find(types, &name).cloned() else {
        st.type_ask = None;
        return;
    };
    let dropped = part_types::params_dropped(c, Some(&t));
    let what = if dropped.is_empty() {
        format!("Parameters not in {} will be deleted: none.", t.name)
    } else {
        format!("Parameters not in {} will be deleted: {}.", t.name, dropped.join(", "))
    };
    let mut answer: Option<bool> = None;
    let ctx = ui.ctx().clone();
    DlgWin::new("Apply Template", st.shot)
        .size([460.0, 200.0])
        .min_size([380.0, 170.0])
        .show(&ctx, |ui| {
            ui.label(format!("Apply template {}?", t.name));
            ui.add_space(6.0);
            ui.label(what.as_str());
            ui.add_space(6.0);
            match ui_kit::dialog_labels(ui, &["Apply", "Cancel"]) {
                Some(0) => answer = Some(true),
                Some(_) => answer = Some(false),
                None => {}
            }
        });
    if DlgWin::take_cancel(&ctx) {
        answer = Some(false);
    }
    match answer {
        Some(true) => {
            part_types::switch_part_type(c, Some(&t));
            st.type_ask = None;
        }
        Some(false) => st.type_ask = None,
        None => {}
    }
}

/// The Parameters tab: the parameters (the component's Type template first), then the purchase links, one of them
/// preferred. Each table has its buttons above it and the two tables are as tall as each other: together they fill
/// the height `h` of the tab, under its title and buttons.
fn params_tab(ui: &mut egui::Ui, st: &mut LibDocState, c: &mut LibComponent, types: &[part_types::PartType], h: f32) {
    let top = ui.cursor().min.y;
    let sp = ui.spacing().item_spacing.y;
    let line = ui.text_style_height(&egui::TextStyle::Body);
    // Names are fixed by the Type's template; values are edited in the table. Required ones are marked *, the unit shown.
    ui.label(ui_kit::bold_text("Parameters"));
    ui.add_space(TITLE_GAP);
    let editing = st.param_edit.is_some();
    let mut act: Option<&str> = None;
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::TextEdit::singleline(&mut st.new_key).hint_text("Name").desired_width(110.0));
        ui.add(egui::TextEdit::singleline(&mut st.new_val).hint_text("Value").desired_width(100.0));
        if ui_kit::bordered_button_enabled(ui, !st.new_key.trim().is_empty(), if editing { "Apply" } else { "Add" }, EDIT_BTN_W).clicked() {
            act = Some("add");
        }
        if ui_kit::bordered_button_enabled(ui, editing || st.param_sel.is_some(), if editing { "Cancel" } else { "Edit" }, EDIT_BTN_W).clicked() {
            act = Some("edit");
        }
        if ui_kit::bordered_button_enabled(ui, st.param_sel.is_some(), "Remove", EDIT_BTN_W).clicked() {
            act = Some("remove");
        }
    });
    ui.add_space(TITLE_GAP);
    // What is left under this table: the purchase links' title, buttons and gaps, and the spacing around the tables.
    // Both tables then come out the same height (only a few rows' floor, so they never collapse).
    let used = ui.cursor().min.y - top;
    let head = SECTION_GAP + line + 2.0 * TITLE_GAP + ui_kit::BTN_H + 2.0 * sp;
    // The room for the two tables, shared by the splitter between them (its share is kept in the egui memory).
    let room = (h - used - head - 2.0 * sp - PARAM_SPLIT_H).max(0.0);
    let frac_key = egui::Id::new("libdoc_param_frac");
    let lo = 2.0 * TABLE_ROW_H + 6.0; // a header and one row
    let frac = ui.data(|d| d.get_temp::<f32>(frac_key)).unwrap_or(0.5);
    let each = if room > 2.0 * lo { (room * frac).clamp(lo, room - lo) } else { room / 2.0 };
    {
        let template = types.iter().find(|t| t.name == c.component_type).cloned();
        let order = part_types::param_order(&c.params, template.as_ref());
        const PARAMS: &str = "libdoc_param_table";
        let defs = [
            ColumnDef::new("name", "Name", true, 150.0),
            ColumnDef::new("unit", "Unit", true, 70.0),
            ColumnDef::new("value", "Value", true, 150.0),
        ];
        let mut saved = SavedColumns::load(ui.ctx(), PARAMS, &defs);
        let ids = saved.set.visible_ids(&defs);
        // The unit of a parameter comes from the template's definition of it.
        let unit_of = |key: &str| {
            template
                .as_ref()
                .and_then(|t| t.params.iter().find(|d| d.name.eq_ignore_ascii_case(key)))
                .and_then(|d| d.unit.clone())
                .unwrap_or_default()
        };
        let view = ListOrder::new(ui.ctx(), PARAMS, &ids, order.len(), &["name", "unit", "value"], |r, k| {
            let (key, val) = &c.params[order[r]];
            SortVal::Text(match k {
                "name" => key.clone(),
                "unit" => unit_of(key),
                _ => val.clone(),
            })
        });
        let mut row = view.display(st.param_sel.and_then(|p| order.iter().position(|&i| i == p)));
        let mut clicked: Option<usize> = None;
        let params = &mut c.params;
        let table = view.apply(Table::new(PARAMS, &[]).height(each + 2.0).columns(&mut saved.set, &defs), &mut clicked);
        table.show(
            ui,
            order.len(),
            &mut row,
            &mut |ui, shown, k, rect, on| {
                let (key, val) = &mut params[order[view.data(shown)]];
                let def = template
                    .as_ref()
                    .and_then(|t| t.params.iter().find(|d| d.name.eq_ignore_ascii_case(key.as_str())));
                let color = if on { egui::Color32::WHITE } else { pal::TEXT };
                match ids[k].as_str() {
                    "name" => {
                        let label = if def.is_some_and(|d| d.required) { format!("{key} *") } else { key.clone() };
                        cell_text(ui, rect, &label, color);
                    }
                    "unit" => cell_text(ui, rect, def.and_then(|d| d.unit.as_deref()).unwrap_or(""), pal::WEAK),
                    _ => {
                        let mut cu = cell_ui(ui, rect);
                        let w = cu.available_width() - 4.0;
                        cu.add(egui::TextEdit::singleline(val).desired_width(w));
                    }
                }
            },
            &mut |_, _| {},
        );
        view.finish(ui.ctx(), PARAMS, clicked);
        saved.end(ui);
        st.param_sel = row.map(|r| order[view.data(r)]);
    }
    // The splitter between the Parameters and the Purchase links tables.
    let dy = hsplit(ui, ui.available_width(), PARAM_SPLIT_H);
    if dy != 0.0 && room > 2.0 * lo {
        ui.data_mut(|d| d.insert_temp(frac_key, ((each + dy) / room).clamp(lo / room, (room - lo) / room)));
    }
    match act {
        Some("add") => {
            let (k, v) = (st.new_key.trim().to_string(), st.new_val.trim().to_string());
            let old = st.param_edit.take();
            lib_edit::edit_param(c, old.as_deref(), &k, &v);
            st.new_key.clear();
            st.new_val.clear();
        }
        Some("edit") if editing => {
            st.param_edit = None;
            st.new_key.clear();
            st.new_val.clear();
        }
        Some("edit") => {
            if let Some((k, v)) = st.param_sel.and_then(|i| c.params.get(i)).cloned() {
                st.new_key = k.clone();
                st.new_val = v;
                st.param_edit = Some(k);
            }
        }
        Some("remove") => {
            if let Some(i) = st.param_sel.take() {
                if i < c.params.len() {
                    c.params.remove(i);
                }
            }
            st.param_edit = None;
        }
        _ => {}
    }

    // Purchase links: Add and Remove above a table of supplier and URL, a radio for the preferred one, and Open to see
    // the page. The table takes the rest of the tab.
    ui.add_space(SECTION_GAP);
    ui.label(ui_kit::bold_text("Purchase links"));
    ui.add_space(TITLE_GAP);
    ui.horizontal(|ui| {
        if ui_kit::bordered_button(ui, "Add", EDIT_BTN_W).clicked() {
            st.buy_sel = Some(lib_edit::add_buy_link(c));
        }
        if ui_kit::bordered_button_enabled(ui, st.buy_sel.is_some(), "Remove", EDIT_BTN_W).clicked() {
            if let Some(i) = st.buy_sel.take() {
                let _ = lib_edit::remove_buy_link(c, i);
            }
        }
    });
    ui.add_space(TITLE_GAP);
    let mut preferred: Option<usize> = None;
    let mut open: Option<String> = None;
    {
        let rest = (top + h - ui.cursor().min.y - sp).max(3.0 * TABLE_ROW_H);
        let links = &mut c.buy_links;
        let n = links.len();
        let defs = [
            ColumnDef::new("supplier", "Supplier", true, 120.0),
            ColumnDef::new("url", "URL", true, 160.0),
            ColumnDef::new("preferred", "Preferred", true, 80.0).locked(),
            ColumnDef::new("open", "", true, EDIT_BTN_W + 8.0),
        ];
        let mut saved = SavedColumns::load(ui.ctx(), "libdoc_buy_table", &defs);
        let ids = saved.set.visible_ids(&defs);
        let view = ListOrder::new(ui.ctx(), "libdoc_buy_table", &ids, n, &["supplier", "url"], |i, k| {
            SortVal::Text(if k == "supplier" { links[i].supplier.clone() } else { links[i].url.clone() })
        });
        let mut sel = view.display(st.buy_sel);
        let mut clicked: Option<usize> = None;
        let table = view.apply(
            Table::new("libdoc_buy_table", &[]).height(rest + 2.0).columns(&mut saved.set, &defs),
            &mut clicked,
        );
        table.show(
            ui,
            n,
            &mut sel,
            &mut |ui, row, k, rect, _| {
                let i = view.data(row);
                match ids[k].as_str() {
                    "supplier" => {
                        let mut cu = cell_ui(ui, rect);
                        let w = cu.available_width() - 4.0;
                        cu.add(egui::TextEdit::singleline(&mut links[i].supplier).desired_width(w));
                    }
                    "url" => {
                        let mut cu = cell_ui(ui, rect);
                        let w = cu.available_width() - 4.0;
                        cu.add(egui::TextEdit::singleline(&mut links[i].url).desired_width(w));
                    }
                    "preferred" => {
                        let mut cu = cell_ui(ui, rect);
                        if cu.radio(links[i].preferred, "").clicked() {
                            preferred = Some(i);
                        }
                    }
                    _ => {
                        let mut cu = cell_ui(ui, rect);
                        let url = links[i].url.trim().to_string();
                        if ui_kit::bordered_button_enabled(&mut cu, !url.is_empty(), "Open", EDIT_BTN_W).clicked() {
                            open = Some(url);
                        }
                    }
                }
            },
            &mut |_, _| {},
        );
        view.finish(ui.ctx(), "libdoc_buy_table", clicked);
        saved.end(ui);
        st.buy_sel = sel.map(|row| view.data(row));
    }
    if let Some(i) = preferred {
        let _ = lib_edit::set_preferred_link(c, i);
    }
    if let Some(url) = open {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}

/// The Pin Map tab: each pin of the shown symbol with the pad it goes to on the shown footprint. Unmapped pins and
/// the pads no pin goes to are shown in the warning colour. Auto maps the pins by number, else by name.
fn pins_tab(ui: &mut egui::Ui, st: &mut LibDocState, c: &mut LibComponent, lib: &Library, sym: Option<&str>, fp: Option<&str>) {
    let (Some(sym), Some(fp)) = (sym, fp) else {
        ui.weak(if fp.is_none() {
            "Add a footprint to map the pins to its pads."
        } else {
            "Choose a symbol to map its pins to pads."
        });
        return;
    };
    let Some(sym_def) = lib.symbol(sym) else {
        ui.weak(format!("No symbol called {sym}"));
        return;
    };
    ui.horizontal(|ui| {
        ui.label(ui_kit::bold_text(format!("Pin map: {sym} on {fp}")));
        if ui_kit::bordered_button(ui, "Auto", EDIT_BTN_W)
            .on_hover_text("Map each pin to the pad with its number, else to the pad named like the pin")
            .clicked()
        {
            if let Err(e) = ld::auto_pin_map(lib, c, sym, fp) {
                st.msg = Some(e);
            }
        }
    });
    ui.add_space(TITLE_GAP);
    let resolved = match ld::resolved_pins(lib, c, sym, fp) {
        Ok(r) => r,
        Err(e) => {
            ui.weak(e);
            return;
        }
    };
    let pads: Vec<String> = lib.footprint(fp).map(|d| d.pads.iter().map(|p| p.number.clone()).collect()).unwrap_or_default();
    let pins: Vec<(String, String)> = sym_def.pins.iter().map(|p| (p.number.clone(), p.name.clone())).collect();
    let defs = [
        ColumnDef::new("pin", "Pin", true, 56.0),
        ColumnDef::new("name", "Name", true, 90.0),
        ColumnDef::new("pad", "Pad", true, 110.0),
    ];
    let mut change: Option<(String, Option<String>)> = None;
    let mut none: Option<usize> = None;
    const PIN_TABLE: &str = "libdoc_pin_table";
    let mut saved = SavedColumns::load(ui.ctx(), PIN_TABLE, &defs);
    let ids = saved.set.visible_ids(&defs);
    // The rows in the sort's order (a header click sorts by Pin, Name or Pad).
    let view = ListOrder::new(ui.ctx(), PIN_TABLE, &ids, pins.len(), &["pin", "name", "pad"], |i, k| {
        SortVal::Text(match k {
            "pin" => pins[i].0.clone(),
            "name" => pins[i].1.clone(),
            _ => resolved[i].1.clone().unwrap_or_default(),
        })
    });
    let mut clicked: Option<usize> = None;
    let table = view.apply(
        Table::new(PIN_TABLE, &[]).not_selectable().max_body(300.0).columns(&mut saved.set, &defs),
        &mut clicked,
    );
    table.show(
        ui,
        pins.len(),
        &mut none,
        &mut |ui, n, k, rect, _| {
            let i = view.data(n);
            let (num, name) = &pins[i];
            let pad = &resolved[i].1;
            let color = if pad.is_none() { WARN_COL } else { pal::TEXT };
            match ids[k].as_str() {
                "pin" => cell_text(ui, rect, num, color),
                "name" => cell_text(ui, rect, name, color),
                _ => {
                    let mut chosen = pad.clone();
                    let mut cu = cell_ui(ui, rect);
                    cell_combo(&mut cu, ("libdoc_pin_pad", num.clone()), pad.as_deref().unwrap_or("(none)"), |ui| {
                        ui.selectable_value(&mut chosen, None, "(none)");
                        for p in &pads {
                            ui.selectable_value(&mut chosen, Some(p.clone()), p.as_str());
                        }
                    });
                    if chosen != *pad {
                        change = Some((num.clone(), chosen));
                    }
                }
            }
        },
        &mut |_, _| {},
    );
    view.finish(ui.ctx(), PIN_TABLE, clicked);
    saved.end(ui);
    if let Some((pin, pad)) = change {
        if let Err(e) = ld::set_pin_pad(lib, c, sym, fp, &pin, pad.as_deref()) {
            st.msg = Some(e);
        }
    }
    let unmapped = resolved.iter().filter(|(_, p)| p.is_none()).count();
    let unused = lib_edit::unused_pads(&pads, &resolved);
    if unmapped > 0 {
        ui.colored_label(
            WARN_COL,
            format!("{unmapped} pin{} not mapped to a pad", if unmapped == 1 { " is" } else { "s are" }),
        );
    }
    if !unused.is_empty() {
        ui.colored_label(WARN_COL, format!("Unused pads: {}", unused.join(", ")));
    }
}

/// The Symbols document: the table of symbols, then the selected one: preview, properties and pins.
fn symbols_view(ui: &mut egui::Ui, st: &mut LibDocState, lib: &mut Library) -> bool {
    let mut wrote = false;
    let dirty = match &st.orig {
        Some(o) => st.sym.as_ref().is_some_and(|s| lib.symbols.iter().find(|d| &d.name == o) != Some(s)),
        None => false,
    };
    let has_sel = st.orig.is_some();
    let mut act: Option<&str> = None;
    let builtin = ld::builtin_symbol_names();
    ui.horizontal(|ui| {
        if ui_kit::fit_button(ui, "New", BUTTONS).clicked() {
            act = Some("new");
        }
        if ui_kit::fit_button_enabled(ui, has_sel, "Duplicate", BUTTONS).clicked() {
            act = Some("dup");
        }
        if ui_kit::fit_button_enabled(ui, has_sel, "Delete", BUTTONS).clicked() {
            act = Some("del");
        }
        ui.menu_button("Copy built-in ▾", |ui| {
            for n in &builtin {
                if ui.button(*n).clicked() {
                    act = Some(*n);
                    ui.close_menu();
                }
            }
        });
        if ui_kit::fit_button_enabled(ui, dirty, "Save", BUTTONS).clicked() {
            act = Some("save");
        }
        if dirty {
            ui.weak("changed, not saved");
        }
    });
    match act {
        Some("new") => match ld::new_symbol(lib) {
            Ok(n) => {
                pick(st, lib, LibView::Symbols, &n);
                wrote = true;
            }
            Err(e) => st.msg = Some(e),
        },
        Some("dup") => {
            if let Some(d) = st.orig.as_deref().and_then(|o| lib.symbols.iter().find(|d| d.name == o)).cloned() {
                match ld::add_symbol_copy(lib, d) {
                    Ok(n) => {
                        pick(st, lib, LibView::Symbols, &n);
                        wrote = true;
                    }
                    Err(e) => st.msg = Some(e),
                }
            }
        }
        Some("del") => {
            if let Some(o) = st.orig.clone() {
                match ld::delete_symbol(lib, &o) {
                    Ok(()) => {
                        clear_sel(st);
                        st.msg = Some(format!("Deleted '{o}'"));
                        wrote = true;
                    }
                    Err(e) => st.msg = Some(e),
                }
            }
        }
        Some("save") => {
            if let Some(s) = st.sym.clone() {
                match ld::save_symbol(lib, st.orig.clone().as_deref(), s.clone()) {
                    Ok(()) => {
                        st.msg = Some(format!("Saved '{}' to the library", s.name));
                        st.orig = Some(s.name.clone());
                        st.sel = Some(s.name);
                        wrote = true;
                    }
                    Err(e) => st.msg = Some(e),
                }
            }
        }
        Some(built) => match builtin_symbol(built).map(|d| ld::add_symbol_copy(lib, d)) {
            Some(Ok(n)) => {
                pick(st, lib, LibView::Symbols, &n);
                wrote = true;
            }
            Some(Err(e)) => st.msg = Some(e),
            None => {}
        },
        None => {}
    }

    ui.add_space(SECTION_GAP);
    let total = lib.symbols.len();
    let rows: Vec<(String, String, Vec<String>)> = lib
        .symbols
        .iter()
        .map(|s| {
            let used = ld::symbol_users(lib, &s.name).len();
            (
                s.name.clone(),
                s.description.clone(),
                vec![
                    s.name.clone(),
                    s.prefix.clone(),
                    s.pins.len().to_string(),
                    used.to_string(),
                    s.description.clone(),
                ],
            )
        })
        .collect();
    let searching = !st.search.trim().is_empty();
    let rows = filtered(st, rows);
    let count = count_text("symbol", rows.len(), total, searching);
    let msg = st.msg.clone();
    let cols = [
        Col::new("Name", 0.0).min(120.0),
        Col::new("Prefix", 0.0).min(60.0),
        Col::new("Pins", 0.0).min(50.0),
        Col::new("Used by", 0.0).min(70.0),
        Col::new("Description", 0.0).min(150.0),
    ];
    let idx = st.sel.as_ref().and_then(|s| rows.iter().position(|(n, _)| n == s));
    let split = Split::begin(ui, "symbols");
    let picked = split.left(ui, |ui| {
        search_box(ui, &mut st.search);
        list_table(
            ui,
            "libdoc_sym_list",
            &cols,
            &rows.iter().map(|(_, c)| c.clone()).collect::<Vec<_>>(),
            idx,
            &count,
            msg.as_deref(),
        )
    });
    if let Some(i) = picked {
        let name = rows[i].0.clone();
        pick(st, lib, LibView::Symbols, &name);
    }
    split.right(ui, |ui| match st.sym.take() {
        Some(mut s) => {
            let key = st.orig.clone().unwrap_or_default();
            if let Some(e) = symbol_editor(ui, &key, &mut s) {
                st.msg = Some(e);
            }
            st.sym = Some(s);
        }
        None => {
            ui.weak("Select a symbol to edit it, or make one with New.");
        }
    });
    split.end(ui);
    wrote
}

/// The editor of one symbol: its name, prefix, value and description, a preview, and below them the canvas of its
/// drawing (its pins and shapes; their properties are in the Properties panel).
fn symbol_editor(ui: &mut egui::Ui, key: &str, s: &mut SymbolDef) -> Option<String> {
    let row = props_beside(ui, 240.0, 170.0 + THUMB_LABEL_H, |ui| {
        ui.label(ui_kit::bold_text("Symbol"));
        ui.add_space(TITLE_GAP);
        ui_kit::prop_row(ui, "Name", |ui| ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(FIELD_W)));
        ui_kit::prop_row(ui, "Reference prefix", |ui| {
            ui.add(egui::TextEdit::singleline(&mut s.prefix).desired_width(120.0))
        });
        ui_kit::prop_row(ui, "Default value", |ui| {
            ui.add(egui::TextEdit::singleline(&mut s.default_value).desired_width(FIELD_W))
        });
        ui_kit::prop_row(ui, "Description", |ui| {
            ui.add(egui::TextEdit::singleline(&mut s.description).desired_width(FIELD_W))
        });
    });
    // The thumbnail shows the part the canvas shows (all of the symbol for "All parts").
    let (alt, part) = sym_canvas::shown_part(ui.ctx(), key, s);
    thumb(ui, row, "Symbol", |p, r| paint_symbol_part(p, r, s, alt, part));
    ui.add_space(SECTION_GAP);
    sym_canvas::show(ui, key, s)
}

/// The Properties panel of a library document: the properties of the selected object of its canvas (a symbol's
/// pins and shapes, a footprint's pads and graphics), or of the whole symbol or footprint when nothing is selected.
pub(super) fn properties_ui(ui: &mut egui::Ui, st: &mut LibDocState, view: LibView) {
    let key = st.orig.clone().unwrap_or_default();
    match view {
        LibView::Symbols => match st.sym.as_mut() {
            Some(s) => {
                if let Some(e) = sym_canvas::props(ui, &key, s) {
                    st.msg = Some(e);
                }
            }
            None => {
                ui.weak("Select a symbol to see its properties.");
            }
        },
        LibView::Footprints => match st.fp.as_mut() {
            Some(f) => {
                if let Some(e) = fp_canvas::props_pane(ui, &key, f) {
                    st.msg = Some(e);
                }
            }
            None => {
                ui.weak("Select a footprint to see its properties.");
            }
        },
        _ => {
            ui.weak("No properties here.");
        }
    }
}

/// The Footprints document: the table of footprints, then the selected one: preview, properties and pads.
fn footprints_view(ui: &mut egui::Ui, st: &mut LibDocState, lib: &mut Library) -> bool {
    let mut wrote = false;
    let dirty = match &st.orig {
        Some(o) => st.fp.as_ref().is_some_and(|f| lib.footprints.iter().find(|d| &d.name == o) != Some(f)),
        None => false,
    };
    let has_sel = st.orig.is_some();
    let mut act: Option<String> = None;
    let presets: Vec<&'static str> = crate::wizard::presets().into_iter().map(|(n, _)| n).collect();
    let builtin = ld::builtin_footprint_names();
    ui.horizontal(|ui| {
        ui.menu_button("New ▾", |ui| {
            for n in &presets {
                if ui.button(*n).clicked() {
                    act = Some(format!("new:{n}"));
                    ui.close_menu();
                }
            }
        });
        if ui_kit::fit_button_enabled(ui, has_sel, "Duplicate", BUTTONS).clicked() {
            act = Some("dup".into());
        }
        if ui_kit::fit_button_enabled(ui, has_sel, "Delete", BUTTONS).clicked() {
            act = Some("del".into());
        }
        ui.menu_button("Copy built-in ▾", |ui| {
            for n in &builtin {
                if ui.button(*n).clicked() {
                    act = Some(format!("copy:{n}"));
                    ui.close_menu();
                }
            }
        });
        if ui_kit::fit_button_enabled(ui, dirty, "Save", BUTTONS).clicked() {
            act = Some("save".into());
        }
        if dirty {
            ui.weak("changed, not saved");
        }
    });
    match act.as_deref() {
        Some(a) if a.starts_with("new:") => match ld::new_footprint_from_preset(lib, &a["new:".len()..]) {
            Ok(n) => {
                pick(st, lib, LibView::Footprints, &n);
                wrote = true;
            }
            Err(e) => st.msg = Some(e),
        },
        Some(a) if a.starts_with("copy:") => match builtin_footprint(&a["copy:".len()..]).map(|d| ld::add_footprint_copy(lib, d)) {
            Some(Ok(n)) => {
                pick(st, lib, LibView::Footprints, &n);
                wrote = true;
            }
            Some(Err(e)) => st.msg = Some(e),
            None => {}
        },
        Some("dup") => {
            if let Some(d) = st.orig.as_deref().and_then(|o| lib.footprints.iter().find(|d| d.name == o)).cloned() {
                match ld::add_footprint_copy(lib, d) {
                    Ok(n) => {
                        pick(st, lib, LibView::Footprints, &n);
                        wrote = true;
                    }
                    Err(e) => st.msg = Some(e),
                }
            }
        }
        Some("del") => {
            if let Some(o) = st.orig.clone() {
                match ld::delete_footprint(lib, &o) {
                    Ok(()) => {
                        clear_sel(st);
                        st.msg = Some(format!("Deleted '{o}'"));
                        wrote = true;
                    }
                    Err(e) => st.msg = Some(e),
                }
            }
        }
        Some("save") => {
            if let Some(f) = st.fp.clone() {
                match ld::save_footprint(lib, st.orig.clone().as_deref(), f.clone()) {
                    Ok(()) => {
                        st.msg = Some(format!("Saved '{}' to the library", f.name));
                        st.orig = Some(f.name.clone());
                        st.sel = Some(f.name);
                        wrote = true;
                    }
                    Err(e) => st.msg = Some(e),
                }
            }
        }
        _ => {}
    }

    ui.add_space(SECTION_GAP);
    let total = lib.footprints.len();
    let rows: Vec<(String, String, Vec<String>)> = lib
        .footprints
        .iter()
        .map(|f| {
            let used = ld::footprint_users(lib, &f.name).len();
            (
                f.name.clone(),
                f.description.clone(),
                vec![f.name.clone(), f.pads.len().to_string(), used.to_string(), f.description.clone()],
            )
        })
        .collect();
    let searching = !st.search.trim().is_empty();
    let rows = filtered(st, rows);
    let count = count_text("footprint", rows.len(), total, searching);
    let msg = st.msg.clone();
    let cols = [
        Col::new("Name", 0.0).min(120.0),
        Col::new("Pads", 0.0).min(50.0),
        Col::new("Used by", 0.0).min(70.0),
        Col::new("Description", 0.0).min(150.0),
    ];
    let idx = st.sel.as_ref().and_then(|s| rows.iter().position(|(n, _)| n == s));
    let split = Split::begin(ui, "footprints");
    let picked = split.left(ui, |ui| {
        search_box(ui, &mut st.search);
        list_table(
            ui,
            "libdoc_fp_list",
            &cols,
            &rows.iter().map(|(_, c)| c.clone()).collect::<Vec<_>>(),
            idx,
            &count,
            msg.as_deref(),
        )
    });
    if let Some(i) = picked {
        let name = rows[i].0.clone();
        pick(st, lib, LibView::Footprints, &name);
    }
    split.right(ui, |ui| match st.fp.take() {
        Some(mut f) => {
            footprint_editor(ui, st, &mut f);
            st.fp = Some(f);
        }
        None => {
            ui.weak("Select a footprint to edit it, or make one with New.");
        }
    });
    split.end(ui);
    wrote
}

/// The editor of one footprint: its name, a 2D preview, and its pads (shape, size, position and hole, in mm).
fn footprint_editor(ui: &mut egui::Ui, st: &mut LibDocState, f: &mut FootprintDef) {
    let row = props_beside(ui, 240.0, 170.0 + THUMB_LABEL_H, |ui| {
        ui.label(ui_kit::bold_text("Footprint"));
        ui.add_space(TITLE_GAP);
        ui_kit::prop_row(ui, "Name", |ui| ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(FIELD_W)));
        ui_kit::prop_row(ui, "Reference prefix", |ui| {
            ui.add(egui::TextEdit::singleline(&mut f.prefix).desired_width(120.0))
        });
        ui_kit::prop_row(ui, "Description", |ui| {
            ui.add(egui::TextEdit::singleline(&mut f.description).desired_width(FIELD_W))
        });
    });
    thumb(ui, row, "Footprint", |p, r| paint_footprint(p, r, f));
    ui.add_space(SECTION_GAP);
    let key = st.orig.clone().unwrap_or_default();
    if let Some(e) = fp_canvas::show(ui, &key, f) {
        st.msg = Some(e);
    }
}

impl WorkbenchApp {
    /// Opens the document of `view` of library `library` in the central area (made when it is not there yet).
    /// Returns its id.
    pub(super) fn open_lib_view(&mut self, library: &str, view: LibView) -> u64 {
        let pi = self.lib_items_pi();
        let found = self.ws.projects[pi]
            .docs
            .iter()
            .find(|d| matches!(&d.kind, DocKind::LibDoc(r) if r.library == library && r.view == view))
            .map(|d| d.id);
        let id = match found {
            Some(id) => id,
            None => {
                let id = self.ws.next_id;
                self.ws.next_id += 1;
                let kind = DocKind::LibDoc(Box::new(LibDocRef {
                    library: library.to_string(),
                    view,
                    project_lib: None,
                }));
                self.ws.projects[pi].docs.push(Document {
                    id,
                    name: lib_doc_name(library, view),
                    kind,
                });
                id
            }
        };
        self.open_doc(id);
        id
    }

    /// The hidden project that holds the library documents (created when it is not there yet).
    fn lib_items_pi(&mut self) -> usize {
        match self.ws.projects.iter().position(is_library_items) {
            Some(pi) => pi,
            None => {
                self.ws.projects.push(Project::new(LIB_ITEMS_PROJECT.into()));
                self.ws.projects.len() - 1
            }
        }
    }

    /// Opens the document of `view` of the project library of project `pi` in the central area (the Libs folder's
    /// Project Library node). Its views edit the project's copies. Returns the document's id.
    pub(super) fn open_project_lib_view(&mut self, pi: usize, view: LibView) -> u64 {
        let lib_doc = projlib_ops::ensure_doc(&mut self.ws, pi);
        let hidden = self.lib_items_pi();
        let found = self.ws.projects[hidden]
            .docs
            .iter()
            .find(|d| matches!(&d.kind, DocKind::LibDoc(r) if r.project_lib == Some(lib_doc) && r.view == view))
            .map(|d| d.id);
        let id = match found {
            Some(id) => id,
            None => {
                let id = self.ws.next_id;
                self.ws.next_id += 1;
                let kind = DocKind::LibDoc(Box::new(LibDocRef {
                    library: String::new(),
                    view,
                    project_lib: Some(lib_doc),
                }));
                self.ws.projects[hidden].docs.push(Document {
                    id,
                    name: project_lib_doc_name(view),
                    kind,
                });
                id
            }
        };
        self.open_doc(id);
        id
    }

    /// The library an editor of project library `pi` works on: the one the editor kept when the project's copies are
    /// the same as it, otherwise the project's contents (a change made elsewhere is read again, its undo steps start over).
    fn project_lib_for(&self, st: &mut LibDocState, pi: usize) -> Library {
        let plib = lookup::project_library(&self.ws.projects[pi]);
        match st.lib.take() {
            Some(l) if projlib_ops::same_as(&l, plib) => l,
            _ => {
                st.steps.forget();
                projlib_ops::library_of(plib)
            }
        }
    }

    /// Writes the editor's library back into project `pi` when it differs (the project's library document is then
    /// modified). Returns true when something was written.
    fn sync_project_lib(&mut self, pi: usize, lib: &Library) -> bool {
        if projlib_ops::same_as(lib, lookup::project_library(&self.ws.projects[pi])) {
            return false;
        }
        let doc = projlib_ops::store_library(&mut self.ws, pi, lib);
        self.state(doc).modified = true;
        true
    }

    /// Opens the Footprints document of `library` with the footprint `name` picked (Edit in Footprint of a board component).
    pub(super) fn open_lib_footprint(&mut self, library: &str, name: &str) {
        let lib = self.libs.open_lib(library);
        let id = self.open_lib_view(library, LibView::Footprints);
        let st = self.lib_docs.entry(id).or_default();
        pick(st, &lib, LibView::Footprints, name);
    }

    /// Draws the library document `id` in the central area. Returns false: a library document changes no
    /// project document, so the project is not marked modified.
    pub(super) fn view_lib_doc(&mut self, ui: &mut egui::Ui, id: u64, acts: &mut Vec<Action>) -> bool {
        let _ = acts;
        let Some(Document { kind: DocKind::LibDoc(r), .. }) = find_doc(&self.ws, id) else {
            ui.label("Not a library document");
            return false;
        };
        let r: LibDocRef = (**r).clone();
        if let Some(lib_doc) = r.project_lib {
            return self.view_project_lib_doc(ui, id, lib_doc, r.view);
        }
        if !self.libs.names.contains(&r.library) {
            ui.label(format!("The library {} is not in the library folder any more.", r.library));
            return false;
        }
        let mut st = self.lib_docs.remove(&id).unwrap_or_default();
        let mut lib = match st.lib.take() {
            Some(l) => l,
            None => self.libs.open_lib(&r.library),
        };
        st.shot = self.shot_path.is_some();
        let wrote = draw_lib_doc(ui, &mut st, &mut lib, r.view);
        let idle = !ui.ctx().is_using_pointer() && !ui.ctx().wants_keyboard_input();
        observe_lib(&mut st, &lib, idle);
        st.lib = Some(lib);
        self.lib_docs.insert(id, st);
        if wrote {
            self.libraries_changed();
        }
        false
    }

    /// Draws a project library's view `view` (the project copies of `lib_doc`). The copies are written back to the
    /// project after the frame; the general library is never touched. Returns false: the view changes no document
    /// itself (the project's library document is marked modified).
    fn view_project_lib_doc(&mut self, ui: &mut egui::Ui, id: u64, lib_doc: u64, view: LibView) -> bool {
        let Some(pi) = self.ws.projects.iter().position(|p| p.docs.iter().any(|d| d.id == lib_doc)) else {
            ui.label("The project of this library is not open any more.");
            return false;
        };
        let mut st = self.lib_docs.remove(&id).unwrap_or_default();
        let mut lib = self.project_lib_for(&mut st, pi);
        st.shot = self.shot_path.is_some();
        draw_lib_doc(ui, &mut st, &mut lib, view);
        let idle = !ui.ctx().is_using_pointer() && !ui.ctx().wants_keyboard_input();
        observe_lib(&mut st, &lib, idle);
        self.sync_project_lib(pi, &lib);
        st.lib = Some(lib);
        self.lib_docs.insert(id, st);
        false
    }

    /// Undo or redo of a project library view: the copies it changes are written back to the project.
    fn project_lib_history_step(&mut self, id: u64, lib_doc: u64, redo: bool) -> bool {
        let Some(pi) = self.ws.projects.iter().position(|p| p.docs.iter().any(|d| d.id == lib_doc)) else {
            return false;
        };
        let Some(mut st) = self.lib_docs.remove(&id) else { return false };
        let mut lib = self.project_lib_for(&mut st, pi);
        let done = lib_step(&mut st, &mut lib, redo);
        if done {
            self.sync_project_lib(pi, &lib);
        }
        st.lib = Some(lib);
        self.lib_docs.insert(id, st);
        done
    }

    /// Edit > Undo and Redo of library document `id`: steps its change history (`LibSnap`) and writes the library
    /// files back. Returns false when there is no step.
    pub(super) fn lib_history_step(&mut self, id: u64, redo: bool) -> bool {
        let Some(Document { kind: DocKind::LibDoc(r), .. }) = find_doc(&self.ws, id) else {
            return false;
        };
        if let Some(lib_doc) = r.project_lib {
            return self.project_lib_history_step(id, lib_doc, redo);
        }
        let library = r.library.clone();
        if !self.libs.names.contains(&library) {
            return false;
        }
        let Some(mut st) = self.lib_docs.remove(&id) else { return false };
        let mut lib = match st.lib.take() {
            Some(l) => l,
            None => self.libs.open_lib(&library),
        };
        let done = lib_step(&mut st, &mut lib, redo);
        st.lib = Some(lib);
        self.lib_docs.insert(id, st);
        if done {
            self.libraries_changed();
        }
        done
    }

    /// (can undo, can redo) of library document `id`.
    pub(super) fn lib_history_flags(&self, id: u64) -> (bool, bool) {
        self.lib_docs.get(&id).map_or((false, false), |st| (st.steps.can_undo(), st.steps.can_redo()))
    }

    /// After a library was written: the other library documents read it again when next drawn, and the
    /// active library (the Components panel) is read again.
    pub(super) fn libraries_changed(&mut self) {
        for st in self.lib_docs.values_mut() {
            st.lib = None;
            // The library changed under every document: each takes the state it reads next as its base (no step).
            st.steps.forget();
        }
        if !self.libs.active.is_empty() {
            self.lib = self.libs.open_lib(&self.libs.active.clone());
        }
    }

    /// Makes library `name` the active one (the Components panel and the editors use it).
    pub(super) fn choose_library(&mut self, name: &str) {
        if self.lib.name() != name || self.lib_project || self.kicad.active {
            self.lib = self.libs.open_lib(name);
            self.libs.active = name.to_string();
        }
        self.lib_project = false;
        self.kicad.active = false;
        self.lib_sel = 0;
        self.status = format!("Library {name}");
        // The active library is the default one: it is what the next start opens (the radio in General).
        if self.prefs.default_library != name {
            self.prefs.default_library = name.to_string();
            if self.shot_path.is_none() {
                self.prefs.save();
            }
        }
    }

    /// A library was renamed (`to` is its new name) or deleted (`to` None): its documents follow the new name,
    /// or close and leave the hidden project.
    pub(super) fn retarget_lib_docs(&mut self, from: &str, to: Option<&str>) {
        let Some(pi) = self.ws.projects.iter().position(is_library_items) else {
            return;
        };
        let mut gone: Vec<u64> = vec![];
        let docs = &mut self.ws.projects[pi].docs;
        let mut i = 0;
        while i < docs.len() {
            let hit = matches!(&docs[i].kind, DocKind::LibDoc(r) if r.library == from);
            if !hit {
                i += 1;
                continue;
            }
            match to {
                Some(new) => {
                    let view = match &mut docs[i].kind {
                        DocKind::LibDoc(r) => {
                            r.library = new.to_string();
                            r.view
                        }
                        _ => unreachable!("checked above"),
                    };
                    docs[i].name = lib_doc_name(new, view);
                    i += 1;
                }
                None => {
                    gone.push(docs[i].id);
                    docs.remove(i);
                }
            }
        }
        for id in gone {
            self.close_tab(id);
            self.lib_docs.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_titles_name_the_library_and_the_view() {
        assert_eq!(lib_doc_name("Team", LibView::Components), "Library Team: Components");
        assert_eq!(lib_doc_name("Team", LibView::Footprints), "Library Team: Footprints");
        assert_eq!(LibView::from_key("Symbols"), Some(LibView::Symbols));
        assert_eq!(LibView::from_key("nope"), None);
    }

    #[test]
    fn count_line_names_the_document_only() {
        assert_eq!(count_text("symbol", 114, 114, false), "114 symbols");
        assert_eq!(count_text("component", 270, 270, false), "270 components");
        assert_eq!(count_text("footprint", 142, 142, false), "142 footprints");
        assert_eq!(count_text("template", 17, 17, false), "17 templates");
    }

    #[test]
    fn count_line_singular_and_empty() {
        assert_eq!(count_text("symbol", 1, 1, false), "1 symbol");
        assert_eq!(count_text("template", 0, 0, false), "0 templates");
        assert_eq!(count_text("footprint", 0, 1, true), "0 of 1 footprint");
    }

    #[test]
    fn count_line_while_searching() {
        assert_eq!(count_text("symbol", 12, 114, true), "12 of 114 symbols");
        assert_eq!(count_text("component", 1, 270, true), "1 of 270 components");
        assert_eq!(count_text("template", 3, 17, true), "3 of 17 templates");
    }

    #[test]
    fn search_matches_name_or_description() {
        assert!(hit("", "R1", ""));
        assert!(hit("RES", "R_RESISTOR", ""));
        assert!(hit("ohm", "R1", "10 Ohm resistor"));
        assert!(!hit("cap", "R1", "resistor"));
    }
}

#[cfg(test)]
mod undo_tests {
    use super::*;

    fn empty_lib() -> Library {
        Library {
            dir: std::path::PathBuf::new(),
            items: vec![],
            symbols: vec![],
            footprints: vec![],
            persist: false,
            mem_types: None,
            last_error: None,
        }
    }

    /// One settled frame of a library document.
    fn frame(st: &mut LibDocState, lib: &Library) {
        observe_lib(st, lib, true);
    }

    #[test]
    fn a_library_entry_rename_is_one_step_undone_and_redone() {
        let mut lib = empty_lib();
        lib.items.push(LibComponent {
            name: "A".into(),
            ..LibComponent::blank()
        });
        let mut st = LibDocState::default();
        frame(&mut st, &lib);
        lib.items[0].name = "B".into();
        frame(&mut st, &lib);
        assert!(st.steps.can_undo());
        assert!(lib_step(&mut st, &mut lib, false));
        assert_eq!(lib.items[0].name, "A");
        assert!(lib_step(&mut st, &mut lib, true));
        assert_eq!(lib.items[0].name, "B");
        assert!(!lib_step(&mut st, &mut lib, true), "nothing more to redo");
    }

    #[test]
    fn a_new_and_a_deleted_entry_are_steps_and_a_pick_is_not() {
        let mut lib = empty_lib();
        let mut st = LibDocState::default();
        frame(&mut st, &lib);
        lib.items.push(LibComponent {
            name: "New".into(),
            ..LibComponent::blank()
        });
        frame(&mut st, &lib);
        // Picking the entry is no step: the history starts from the entry picked.
        pick_entry(&mut st, &lib, LibView::Components, "New");
        let now = lib_snap(&st, &lib);
        st.steps.rebase(now);
        lib.items.clear();
        clear_sel(&mut st);
        frame(&mut st, &lib);
        assert!(lib_step(&mut st, &mut lib, false));
        assert_eq!(lib.items.len(), 1, "the delete is undone");
        assert_eq!(st.orig.as_deref(), Some("New"), "the entry picked comes back with it");
    }

    #[test]
    fn a_draft_edit_is_one_step_once_it_settles() {
        let mut lib = empty_lib();
        lib.items.push(LibComponent {
            name: "R".into(),
            description: "one".into(),
            ..LibComponent::blank()
        });
        let mut st = LibDocState::default();
        pick_entry(&mut st, &lib, LibView::Components, "R");
        let now = lib_snap(&st, &lib);
        st.steps.rebase(now);
        // A text field has the keyboard: the typing is no step while it goes on.
        st.comp.as_mut().unwrap().description = "tw".into();
        observe_lib(&mut st, &lib, false);
        st.comp.as_mut().unwrap().description = "two".into();
        observe_lib(&mut st, &lib, false);
        assert!(!st.steps.can_undo());
        observe_lib(&mut st, &lib, true);
        assert!(lib_step(&mut st, &mut lib, false));
        assert_eq!(st.comp.as_ref().unwrap().description, "one");
    }
}
