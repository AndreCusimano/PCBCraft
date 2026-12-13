//! Tables with resizable columns, drawn by hand (header with draggable separators). The widths live in the
//! egui memory under a key, so they last for the session; the first `lead` columns can be shared by several
//! tables (the Layer Stack Manager keeps "#" and "Name" the same in its three bands).
use crate::ui_kit::{self, pal};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Context, Id, Rect, Sense, Stroke, Ui};
use serde::{Deserialize, Serialize};

/// Narrowest a column can get (px).
pub const MIN_COL: f32 = 24.0;
/// Height of the header row and of the table rows (px).
pub const ROW_H: f32 = 20.0;

/// Moves the right edge of column `i` by `delta` px; the width never goes under `MIN_COL`. Returns true when
/// the width changed.
pub fn resize_col(widths: &mut [f32], i: usize, delta: f32) -> bool {
    let Some(w) = widths.get_mut(i) else { return false };
    let new = (*w + delta).max(MIN_COL);
    let changed = (new - *w).abs() > f32::EPSILON;
    *w = new;
    changed
}

/// Width of a combo box that fills `avail` px (the room a table cell offers): the same for every row of a column.
pub fn combo_width(avail: f32) -> f32 {
    (avail - 2.0).max(24.0)
}

/// A combo box as wide as the room left in the cell, its text truncated: every combo of a column is equally wide.
pub fn cell_combo<R>(ui: &mut Ui, salt: impl std::hash::Hash, text: impl Into<egui::WidgetText>, contents: impl FnOnce(&mut Ui) -> R) {
    let w = combo_width(ui.available_width());
    // The salt plus this cell's place in the layout: the same salt in two tables (or twice in one) can't clash.
    let id = egui::Id::new(salt).with(ui.next_auto_id());
    crate::ui_kit::combo_px(ui, id, text, w, contents);
}

/// The widths of table `table`: the dragged ones of this session or the saved ones (missing entries taken from
/// `defaults`), and the first `lead` columns from the widths shared under `shared` (when stored).
pub fn load_widths(ctx: &Context, table: &str, shared: Id, defaults: &[f32], lead: usize) -> Vec<f32> {
    let key = Id::new(table);
    let mut w: Vec<f32> = ctx
        .data(|d| d.get_temp::<Vec<f32>>(key))
        .or_else(|| plain_widths(ctx, table))
        .unwrap_or_default();
    w.truncate(defaults.len());
    while w.len() < defaults.len() {
        w.push(0.0);
    }
    // a column never dragged (0 or missing) keeps its default width
    for (v, d) in w.iter_mut().zip(defaults) {
        if *v <= 0.0 {
            *v = *d;
        }
    }
    if let Some(l) = ctx.data(|d| d.get_temp::<Vec<f32>>(shared)) {
        for (i, v) in l.iter().take(lead.min(w.len())).enumerate() {
            w[i] = *v;
        }
    }
    w
}

/// Draws the header row at the cursor: `titles` in cells of `widths`, a draggable separator on the right of
/// each cell (dragging changes `widths` at once and stores them under `key`; the first `lead` columns are
/// also stored under `shared`). `selected` is drawn in the accent colour. Returns the column whose title
/// was clicked. The cursor moves below the row.
pub fn header_row(ui: &mut Ui, table: &str, shared: Id, titles: &[String], widths: &mut [f32], lead: usize, selected: Option<usize>) -> Option<usize> {
    let key = Id::new(table);
    let total: f32 = widths.iter().sum();
    let (rect, _) = ui.allocate_exact_size(vec2(total, ROW_H), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, pal::PANEL_TITLE);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let strong = ui.visuals().strong_text_color();
    let mut clicked = None;
    let mut dragged = false;
    let mut x = rect.left();
    for i in 0..widths.len() {
        let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(widths[i], ROW_H));
        let color = if selected == Some(i) { pal::ACCENT } else { strong };
        let title = titles.get(i).map(String::as_str).unwrap_or("");
        ui.painter().with_clip_rect(cell.intersect(ui.clip_rect())).text(
            pos2(cell.left() + 4.0, cell.center().y),
            Align2::LEFT_CENTER,
            title,
            font.clone(),
            color,
        );
        if ui.interact(cell.shrink2(vec2(4.0, 0.0)), key.with(("title", i)), Sense::click()).clicked() {
            clicked = Some(i);
        }
        x += widths[i];
        let sep = Rect::from_center_size(pos2(x, rect.center().y), vec2(7.0, ROW_H));
        let r = ui.interact(sep, key.with(("sep", i)), Sense::drag());
        if r.hovered() || r.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if r.dragged() && resize_col(widths, i, r.drag_delta().x) {
            dragged = true;
        }
        let col: Color32 = if r.hovered() || r.dragged() { pal::ACCENT } else { pal::PANEL_LINE };
        ui.painter()
            .line_segment([pos2(x, rect.top() + 3.0), pos2(x, rect.bottom() - 3.0)], Stroke::new(1.0_f32, col));
    }
    if dragged {
        let (all, lead_part) = (widths.to_vec(), widths[..lead.min(widths.len())].to_vec());
        ui.ctx().data_mut(|d| {
            d.insert_temp(key, all);
            d.insert_temp(shared, lead_part);
        });
    }
    plain_widths_release(ui, table, widths, dragged);
    clicked
}

// ---- Columns the person arranges: order, shown or hidden, dragged widths ----

/// The columns of a table the person arranged, kept by column id (saved in the preferences). `order` lists
/// every column the table knows, shown or hidden, in display order; `hidden` the ids not shown; `widths` the
/// dragged widths (px) by id (a missing one = not dragged). Pure data: see the methods for the rules.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnSet {
    pub order: Vec<String>,
    pub hidden: Vec<String>,
    pub widths: Vec<(String, f32)>,
}

impl ColumnSet {
    /// The known columns `all` in that order, the ones named in `shown` visible, the rest hidden; no widths.
    #[cfg(test)]
    pub fn with_defaults(all: &[&str], shown: &[&str]) -> Self {
        ColumnSet {
            order: all.iter().map(|s| s.to_string()).collect(),
            hidden: all.iter().filter(|s| !shown.contains(s)).map(|s| s.to_string()).collect(),
            widths: vec![],
        }
    }

    /// The shown column ids, in display order (the columns of the table, left to right).
    pub fn visible(&self) -> Vec<String> {
        self.order.iter().filter(|c| !self.hidden.contains(c)).cloned().collect()
    }

    pub fn knows(&self, id: &str) -> bool {
        self.order.iter().any(|c| c == id)
    }

    pub fn is_shown(&self, id: &str) -> bool {
        self.knows(id) && !self.hidden.iter().any(|h| h == id)
    }

    /// Shows (`on`) or hides a column. Returns false when the column is unknown or when it is the last one
    /// shown (a table keeps one column); true when it now has the wanted state.
    pub fn set_shown(&mut self, id: &str, on: bool) -> bool {
        if !self.knows(id) {
            return false;
        }
        if on {
            self.hidden.retain(|h| h != id);
            true
        } else if !self.is_shown(id) {
            true
        } else if self.visible().len() <= 1 {
            false
        } else {
            self.hidden.push(id.to_string());
            true
        }
    }

    /// Adds a column the table has not known before (a parameter of a new component): it comes last, hidden.
    /// Returns true when it was added.
    pub fn add_known(&mut self, id: &str) -> bool {
        if self.knows(id) {
            return false;
        }
        self.order.push(id.to_string());
        self.hidden.push(id.to_string());
        true
    }

    /// Moves the visible column at position `from` so that it sits before the visible position `to` (`to`
    /// may be the count of visible columns: the end). Hidden columns keep their places relative to the
    /// others. Returns false when nothing would move.
    pub fn move_visible(&mut self, from: usize, to: usize) -> bool {
        let vis = self.visible();
        if from >= vis.len() || to > vis.len() || to == from || to == from + 1 {
            return false;
        }
        let id = vis[from].clone();
        self.order.retain(|c| *c != id);
        let pos = if to < vis.len() {
            self.order.iter().position(|c| *c == vis[to]).unwrap_or(self.order.len())
        } else {
            let last = &vis[vis.len() - 1];
            self.order.iter().rposition(|c| c == last).map_or(self.order.len(), |p| p + 1)
        };
        self.order.insert(pos, id);
        true
    }

    /// The dragged width of a column, 0 when it was never dragged.
    pub fn width(&self, id: &str) -> f32 {
        self.widths.iter().find(|(k, _)| k == id).map_or(0.0, |(_, w)| *w)
    }

    pub fn set_width(&mut self, id: &str, w: f32) {
        match self.widths.iter_mut().find(|(k, _)| k == id) {
            Some(e) => e.1 = w,
            None => self.widths.push((id.to_string(), w)),
        }
    }

    /// Brings the state up to date with the columns a table can show (`defs`): a column the state does not
    /// know yet is added (shown when its definition says so, else hidden, last), and at least one column
    /// stays visible. Columns the state knows but `defs` no longer names keep their place and are skipped
    /// by the table.
    pub fn sync(&mut self, defs: &[ColumnDef]) {
        for d in defs {
            // A state saved when the columns were keyed by their titles: the column takes its id.
            if d.id != d.title && !self.knows(&d.id) && self.knows(&d.title) && !defs.iter().any(|o| o.id == d.title) {
                self.rename(&d.title, &d.id);
            }
            if self.add_known(&d.id) && d.shown {
                self.hidden.retain(|h| *h != d.id);
            }
            // A locked column (a control or a row label) is always shown.
            if d.locked {
                self.hidden.retain(|h| *h != d.id);
            }
        }
        if !self.visible().iter().any(|id| defs.iter().any(|d| d.id == *id)) {
            if let Some(d) = defs.first() {
                self.set_shown(&d.id, true);
            }
        }
    }

    /// Gives column `old` the id `new` (its place, its hidden state and its width stay).
    pub fn rename(&mut self, old: &str, new: &str) {
        for c in self.order.iter_mut().chain(self.hidden.iter_mut()) {
            if c == old {
                *c = new.to_string();
            }
        }
        for (k, _) in self.widths.iter_mut() {
            if k == old {
                *k = new.to_string();
            }
        }
    }

    /// The ids of the columns to draw, in order: the shown ones among `defs` (after `sync`).
    pub fn visible_ids(&mut self, defs: &[ColumnDef]) -> Vec<String> {
        self.sync(defs);
        self.visible().into_iter().filter(|id| defs.iter().any(|d| d.id == *id)).collect()
    }

    /// Back to the defaults of `defs`: every column in its definition order, the shown ones as defined, no
    /// dragged widths.
    pub fn reset_to(&mut self, defs: &[ColumnDef]) {
        *self = ColumnSet {
            order: defs.iter().map(|d| d.id.clone()).collect(),
            hidden: defs.iter().filter(|d| !d.shown).map(|d| d.id.clone()).collect(),
            widths: vec![],
        };
    }
}

/// A column a table can show: its stable id (the key in the saved state), its title, whether it is shown
/// when the person has not arranged the table, and the width it starts with (px). A `locked` column (one
/// that holds controls: a remove button, an eye, a check box; or the row labels) is always shown, keeps its
/// width, is not in the column list and does not sort. A column without a title is locked.
#[derive(Clone, Debug, PartialEq)]
pub struct ColumnDef {
    pub id: String,
    pub title: String,
    pub shown: bool,
    pub width: f32,
    pub locked: bool,
}

impl ColumnDef {
    pub fn new(id: impl Into<String>, title: impl Into<String>, shown: bool, width: f32) -> Self {
        let title: String = title.into();
        let locked = title.is_empty();
        ColumnDef {
            id: id.into(),
            title,
            shown,
            width,
            locked,
        }
    }

    /// Locks the column (see `ColumnDef`): shown, `width` px wide, not listed in the column list, not sorted.
    pub fn locked(mut self) -> Self {
        self.locked = true;
        self
    }
}

/// The saved column state of table `id` in the preferences (created empty on first use; `sync` fills it).
pub fn table_state<'m>(map: &'m mut std::collections::HashMap<String, ColumnSet>, id: &str) -> &'m mut ColumnSet {
    map.entry(id.to_string()).or_default()
}

/// Width a column needs for `text` in the table font, with the cell margins.
fn text_fit(ui: &Ui, text: &str) -> f32 {
    let font = egui::FontId::proportional(12.5);
    let w = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font, Color32::WHITE).size().x);
    w + 14.0
}

/// The header's menu: every column the table knows, with a checkbox to show or hide it (the last shown one
/// cannot be hidden), in a list at most 300 px tall, and "Reset columns".
fn column_popup(ui: &mut Ui, set: &mut ColumnSet, defs: &[ColumnDef]) {
    ui.set_min_width(200.0);
    ui.set_max_width(240.0);
    // The locked columns are not listed (always shown); the last listed one shown cannot be hidden.
    let shown = set.visible().iter().filter(|id| defs.iter().any(|d| d.id == **id && !d.locked)).count();
    egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
        for id in set.order.clone() {
            let Some(d) = defs.iter().find(|d| d.id == id && !d.locked) else { continue };
            let mut on = set.is_shown(&id);
            let last_shown = on && shown <= 1;
            if ui.add_enabled(!last_shown, egui::Checkbox::new(&mut on, d.title.as_str())).changed() {
                set.set_shown(&id, on);
            }
        }
    });
    ui.separator();
    if ui_kit::menu_row(ui, None, None, "Reset columns", "", true) {
        set.reset_to(defs);
        ui.close_menu();
    }
}

/// Keeps the "changed" flag of a table's columns in the UI memory under `key`. On the frame the mouse is let
/// go after a change, asks for the preferences to be saved (`take_columns_save`, once per frame, by the app):
/// a drag changes the widths on every frame, so saving on each one is not wanted.
pub fn columns_release(ui: &Ui, key: Id, changed: bool) {
    let dirty = ui.data(|d| d.get_temp::<bool>(key).unwrap_or(false)) || changed;
    let released = !ui.input(|i| i.pointer.any_down());
    let save = dirty && released;
    ui.data_mut(|d| {
        d.insert_temp(key, dirty && !save);
        if save {
            d.insert_temp(Id::new("ui_kit_table_columns_save"), true);
        }
    });
}

/// True once after a table's column arrangement was changed and let go (see `columns_release`): the caller
/// saves the preferences.
pub fn take_columns_save(ctx: &Context) -> bool {
    let key = Id::new("ui_kit_table_columns_save");
    let pending = ctx.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
    if pending {
        ctx.data_mut(|d| d.remove::<bool>(key));
    }
    pending
}

// ---- Saved widths of the plain tables (`Prefs::table_widths`, by table id) ----

/// Temp-memory keys: the saved widths the app seeds every frame, and the widths queued for the preferences.
const WIDTHS_SEED: &str = "ui_kit_table_widths_seed";
const WIDTHS_QUEUE: &str = "ui_kit_table_widths_queue";

/// Widths by table id (the dragged widths of plain tables, 0 = not dragged).
pub type WidthMap = std::collections::HashMap<String, Vec<f32>>;

/// Gives the tables the widths saved in the preferences. The app calls it every frame before drawing.
pub fn seed_plain_widths(ctx: &Context, saved: &WidthMap) {
    ctx.data_mut(|d| d.insert_temp(Id::new(WIDTHS_SEED), saved.clone()));
}

/// The saved widths of the plain table `id`, if any (see `seed_plain_widths`).
pub fn plain_widths(ctx: &Context, id: &str) -> Option<Vec<f32>> {
    ctx.data(|d| d.get_temp::<WidthMap>(Id::new(WIDTHS_SEED))).and_then(|m| m.get(id).cloned())
}

/// Keeps the dragged widths of plain table `id` (`widths`, `changed` = a drag moved them this frame): on the
/// frame the mouse is let go after a change they are queued for the preferences (`take_plain_widths`), so a drag
/// does not save on every frame.
pub fn plain_widths_release(ui: &Ui, id: &str, widths: &[f32], changed: bool) {
    let key = Id::new(("props_table_widths_dirty", id));
    let dirty = ui.data(|d| d.get_temp::<bool>(key).unwrap_or(false)) || changed;
    let released = !ui.input(|i| i.pointer.any_down());
    let save = dirty && released;
    ui.data_mut(|d| {
        d.insert_temp(key, dirty && !save);
        if save {
            let mut queue: WidthMap = d.get_temp(Id::new(WIDTHS_QUEUE)).unwrap_or_default();
            queue.insert(id.to_string(), widths.to_vec());
            d.insert_temp(Id::new(WIDTHS_QUEUE), queue);
            d.insert_temp(Id::new("ui_kit_table_columns_save"), true);
        }
    });
}

/// The widths the tables queued since the last call (the app stores them in `Prefs::table_widths`).
pub fn take_plain_widths(ctx: &Context) -> WidthMap {
    ctx.data_mut(|d| d.remove_temp::<WidthMap>(Id::new(WIDTHS_QUEUE))).unwrap_or_default()
}

// ---- Column states seen by tables that keep no state of their own (the text tables of the dialogs and lists) ----

/// Temp-memory keys: the saved column states the app seeds every frame, and the states the tables changed.
const COLSETS_SEED: &str = "ui_kit_table_colsets_seed";
const COLSETS_QUEUE: &str = "ui_kit_table_colsets_queue";

/// Column states by table id (`Prefs::table_columns`).
pub type ColumnMap = std::collections::HashMap<String, ColumnSet>;

/// Gives the tables the column states saved in the preferences. The app calls it every frame before drawing.
pub fn seed_column_sets(ctx: &Context, saved: &ColumnMap) {
    ctx.data_mut(|d| d.insert_temp(Id::new(COLSETS_SEED), saved.clone()));
}

/// The state of table `id` as the preferences hold it this frame (see `seed_column_sets`).
pub fn seeded_column_set(ctx: &Context, id: &str) -> ColumnSet {
    ctx.data(|d| d.get_temp::<ColumnMap>(Id::new(COLSETS_SEED)))
        .and_then(|m| m.get(id).cloned())
        .unwrap_or_default()
}

/// Queues the state of table `id` for the preferences (the app merges the queue after the frame).
pub fn queue_column_set(ctx: &Context, id: &str, set: ColumnSet) {
    ctx.data_mut(|d| {
        let mut q: ColumnMap = d.get_temp(Id::new(COLSETS_QUEUE)).unwrap_or_default();
        q.insert(id.to_string(), set);
        d.insert_temp(Id::new(COLSETS_QUEUE), q);
    });
}

/// The column states the tables changed since the last call (the app stores them in `Prefs::table_columns`).
pub fn take_column_sets(ctx: &Context) -> ColumnMap {
    ctx.data_mut(|d| d.remove_temp::<ColumnMap>(Id::new(COLSETS_QUEUE))).unwrap_or_default()
}

/// A list cell's text, shortened with an ellipsis to fit the cell. A shortened text shows the whole text as a tooltip.
pub fn clipped_cell(ui: &mut egui::Ui, rect: egui::Rect, text: &str, color: egui::Color32) {
    let font = egui::FontId::proportional(12.5);
    // The table's cells leave 6 px on each side for the text.
    let room = rect.width() - 12.0;
    let width = |s: &str| ui.fonts(|f| f.layout_no_wrap(s.to_string(), font.clone(), color).size().x);
    let shown = if width(text) <= room {
        text.to_string()
    } else {
        let mut chars: Vec<char> = text.chars().collect();
        let mut out = "…".to_string();
        while chars.pop().is_some() {
            let cand: String = chars.iter().collect::<String>() + "…";
            if width(&cand) <= room {
                out = cand;
                break;
            }
        }
        out
    };
    cell_text(ui, rect, &shown, color);
    if shown != text {
        let id = egui::Id::new(("lib_list_cell", rect.min.x.to_bits(), rect.min.y.to_bits()));
        ui.interact(rect, id, egui::Sense::hover()).on_hover_text(text);
    }
}

/// How a `text_table` is drawn: its whole height (None = as many rows as it has) and whether a row can be selected.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextOpts {
    pub height: Option<f32>,
    pub selectable: bool,
}

impl TextOpts {
    /// Selectable rows filling `h` px.
    pub fn filling(h: f32) -> TextOpts {
        TextOpts {
            height: Some(h),
            selectable: true,
        }
    }

    /// Rows as many as the list has, not selectable (a reference list).
    pub fn plain() -> TextOpts {
        TextOpts {
            height: None,
            selectable: false,
        }
    }
}

/// A table of text rows with the column features: the person chooses the shown columns and their order, drags
/// the widths, and sorts by a header click (natural order). `defs` are the columns (their ids key the cells of
/// `rows`: `rows[r][c]` is the text of row `r` in the column with the position `c` of `defs`). The selection is
/// `sel` (a position in `rows`), kept unless `selectable` is false; `on_row` sees the response of each row (by its
/// position in `rows`: a double click, say). Returns true when the selection changed.
pub fn text_table(
    ui: &mut Ui,
    id: &str,
    defs: &[ColumnDef],
    rows: &[Vec<String>],
    sel: &mut Option<usize>,
    opts: TextOpts,
    on_row: &mut dyn FnMut(usize, &egui::Response),
) -> bool {
    let ctx = ui.ctx().clone();
    let col_of = |cid: &str| defs.iter().position(|d| d.id == cid);
    let sort = sort_get(&ctx, id);
    let before = seeded_column_set(&ctx, id);
    let mut cs = before.clone();
    let ids = cs.visible_ids(defs);
    let mut order: Vec<usize> = (0..rows.len()).collect();
    if let Some((k, desc)) = &sort {
        if let Some(c) = col_of(k) {
            sort_rows(&mut order, *desc, |r| SortVal::Text(rows[r].get(c).cloned().unwrap_or_default()));
        }
    }
    let mut pos = sel.and_then(|o| order.iter().position(|&x| x == o));
    let fit = |row: usize, cid: &str| col_of(cid).and_then(|c| rows[order[row]].get(c).cloned()).unwrap_or_default();
    let mut clicked: Option<usize> = None;
    let table = Table::new(id, &[]).columns(&mut cs, defs).fit_text(&fit);
    let table = match opts.height {
        Some(h) => table.height(h),
        None => table,
    };
    let table = if opts.selectable { table } else { table.not_selectable() };
    let table = match sort_pos(&sort, &ids) {
        Some(p) => table.sortable(p, &mut clicked),
        None => table.header_clicks(&mut clicked),
    };
    let changed = table.show(
        ui,
        rows.len(),
        &mut pos,
        &mut |ui, n, k, rect, on| {
            let text = ids
                .get(k)
                .and_then(|cid| col_of(cid))
                .and_then(|c| rows[order[n]].get(c))
                .map_or("", String::as_str);
            clipped_cell(ui, rect, text, if on { Color32::WHITE } else { pal::TEXT });
        },
        &mut |n, resp| on_row(order[n], resp),
    );
    if changed {
        *sel = pos.map(|p| order[p]);
    }
    sort_clicked(&ctx, id, &ids, clicked);
    let dirty = cs != before;
    if dirty {
        queue_column_set(&ctx, id, cs.clone());
    }
    columns_release(ui, Id::new(("text_table_cols_dirty", id)), dirty);
    changed
}

/// A table of `rows` rows whose cells the caller paints: `cell(ui, row, column id, cell rect, selected)` is called
/// for each shown column of each row (the ids are those of `defs`). Columns are shown, dragged and widened as in
/// `text_table`, which is the same table without a painter of its own. The selection is `sel` (a row position);
/// `on_row` sees the response of each row (a double click, say). Returns true when the selection changed.
#[allow(clippy::too_many_arguments)]
pub fn cell_table(
    ui: &mut Ui,
    id: &str,
    defs: &[ColumnDef],
    rows: usize,
    sel: &mut Option<usize>,
    opts: TextOpts,
    cell: &mut dyn FnMut(&mut Ui, usize, &str, Rect, bool),
    on_row: &mut dyn FnMut(usize, &egui::Response),
) -> bool {
    let ctx = ui.ctx().clone();
    let before = seeded_column_set(&ctx, id);
    let mut cs = before.clone();
    let ids = cs.visible_ids(defs);
    let table = Table::new(id, &[]).columns(&mut cs, defs);
    let table = match opts.height {
        Some(h) => table.height(h),
        None => table,
    };
    let table = if opts.selectable { table } else { table.not_selectable() };
    let changed = table.show(
        ui,
        rows,
        sel,
        &mut |ui, n, k, rect, on| {
            if let Some(cid) = ids.get(k) {
                cell(ui, n, cid, rect, on);
            }
        },
        on_row,
    );
    let dirty = cs != before;
    if dirty {
        queue_column_set(&ctx, id, cs.clone());
    }
    columns_release(ui, Id::new(("cell_table_cols_dirty", id)), dirty);
    changed
}

// ---- Sorting: natural order of texts, the sort of a table, header clicks ----

/// Natural order of two texts: runs of digits compare by their value ("R2" < "R10"), other characters ignore
/// case. Texts that differ only in case or leading zeros still order (the raw texts break the tie).
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    fn digits(it: &mut std::iter::Peekable<std::str::Chars>) -> String {
        let mut s = String::new();
        while let Some(c) = it.peek().copied().filter(|c| c.is_ascii_digit()) {
            s.push(c);
            it.next();
        }
        s
    }
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => break,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let (da, db) = (digits(&mut x), digits(&mut y));
                let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(p), Some(q)) => {
                let ord = p.to_lowercase().next().cmp(&q.to_lowercase().next());
                if ord != Ordering::Equal {
                    return ord;
                }
                x.next();
                y.next();
            }
        }
    }
    a.cmp(b)
}

/// A value a table sorts by: text (natural order) or a number.
#[derive(Clone, Debug, PartialEq)]
pub enum SortVal {
    Text(String),
    Num(f64),
}

impl SortVal {
    pub fn cmp_to(&self, other: &SortVal) -> std::cmp::Ordering {
        match (self, other) {
            (SortVal::Text(a), SortVal::Text(b)) => natural_cmp(a, b),
            (SortVal::Num(a), SortVal::Num(b)) => a.total_cmp(b),
            (SortVal::Num(_), SortVal::Text(_)) => std::cmp::Ordering::Less,
            (SortVal::Text(_), SortVal::Num(_)) => std::cmp::Ordering::Greater,
        }
    }
}

/// Orders the row positions `order` by `key(row)`, descending when `desc`. Stable: equal keys keep their order.
pub fn sort_rows(order: &mut [usize], desc: bool, key: impl Fn(usize) -> SortVal) {
    order.sort_by(|&a, &b| {
        let ord = key(a).cmp_to(&key(b));
        if desc {
            ord.reverse()
        } else {
            ord
        }
    });
}

/// The sort after a click on the header of column `key`: a column not sorted yet sorts ascending, the sorted
/// column flips between ascending and descending.
pub fn next_sort_key(cur: Option<&(String, bool)>, key: &str) -> (String, bool) {
    match cur {
        Some((k, desc)) if k == key => (key.to_string(), !desc),
        _ => (key.to_string(), false),
    }
}

/// The sort of a table, kept in the UI memory under the table id (not saved): the id of the sorted column
/// (`Col` title or `ColumnDef` id) and whether it is descending.
pub fn sort_get(ctx: &Context, id: &str) -> Option<(String, bool)> {
    ctx.data(|d| d.get_temp::<(String, bool)>(Id::new(("ui_kit_table_sort", id))))
}

pub fn sort_set(ctx: &Context, id: &str, sort: Option<(String, bool)>) {
    ctx.data_mut(|d| match sort {
        Some(s) => d.insert_temp(Id::new(("ui_kit_table_sort", id)), s),
        None => d.remove::<(String, bool)>(Id::new(("ui_kit_table_sort", id))),
    });
}

/// Where the sort falls among the columns `keys` (their ids or titles, in display order): the position and
/// the descending flag, for `Table::sortable`. None when the sorted column is not shown.
pub fn sort_pos(sort: &Option<(String, bool)>, keys: &[String]) -> Option<(usize, bool)> {
    let (k, desc) = sort.as_ref()?;
    keys.iter().position(|x| x == k).map(|p| (p, *desc))
}

/// Applies a header click (`clicked`, a position in `keys`) to the sort of table `id`. Returns true when the
/// sort changed.
pub fn sort_clicked(ctx: &Context, id: &str, keys: &[String], clicked: Option<usize>) -> bool {
    let Some(c) = clicked.and_then(|c| keys.get(c)) else { return false };
    let cur = sort_get(ctx, id);
    let next = next_sort_key(cur.as_ref(), c);
    let changed = cur.as_ref() != Some(&next);
    sort_set(ctx, id, Some(next));
    changed
}

// ---- List tables drawn with `Table`: saved columns, sorted row order, selection by data row ----

/// The column arrangement of a list table that keeps none of its own: seeded from the preferences, queued
/// back when it changed (see `end`).
pub struct SavedColumns {
    id: String,
    before: ColumnSet,
    pub set: ColumnSet,
}

impl SavedColumns {
    pub fn load(ctx: &Context, id: &str, defs: &[ColumnDef]) -> Self {
        let mut set = seeded_column_set(ctx, id);
        set.sync(defs);
        SavedColumns {
            id: id.to_string(),
            before: set.clone(),
            set,
        }
    }

    /// Queues the arrangement for the preferences when this frame changed it (a drag saves on release).
    pub fn end(self, ui: &Ui) {
        let dirty = self.set != self.before;
        if dirty {
            queue_column_set(ui.ctx(), &self.id, self.set.clone());
        }
        columns_release(ui, Id::new(("saved_cols_dirty", self.id.as_str())), dirty);
    }
}

/// The rows of a list table in their sort: `order[display] = data row`. The sorted column shows its arrow and
/// a click on a sortable column sorts by it (`apply` before `show`, `finish` after). `key(row, col)` is the
/// value a row sorts by in the column `col` (an id of `ids`); `sortable` names the columns that sort (the
/// others show no arrow, and clicking them does nothing).
pub struct ListOrder {
    pub order: Vec<usize>,
    ids: Vec<String>,
    sort: Option<(String, bool)>,
    sortable: Vec<String>,
}

impl ListOrder {
    pub fn new(ctx: &Context, id: &str, ids: &[String], rows: usize, sortable: &[&str], key: impl Fn(usize, &str) -> SortVal) -> Self {
        let sort = sort_get(ctx, id).filter(|(k, _)| ids.contains(k) && sortable.contains(&k.as_str()));
        // While a cell of the table is edited (a field has the focus, a value is dragged) the rows keep the
        // order they had, so the edited row does not jump; the sort applies again when the edit ends.
        let frozen_id = Id::new(("ui_kit_table_order", id));
        let frozen = if sort.is_some() && table_editing(ctx, id) {
            ctx.data(|d| d.get_temp::<Vec<usize>>(frozen_id)).filter(|o| o.len() == rows)
        } else {
            None
        };
        let order = frozen.unwrap_or_else(|| {
            let mut order: Vec<usize> = (0..rows).collect();
            if let Some((k, desc)) = &sort {
                sort_rows(&mut order, *desc, |r| key(r, k));
            }
            order
        });
        ctx.data_mut(|d| d.insert_temp(frozen_id, order.clone()));
        ListOrder {
            order,
            ids: ids.to_vec(),
            sort,
            sortable: sortable.iter().map(|s| s.to_string()).collect(),
        }
    }

    /// Gives the table the sort arrow (or the header clicks alone) and the place of a header click.
    pub fn apply<'a>(&self, table: Table<'a>, clicked: &'a mut Option<usize>) -> Table<'a> {
        match sort_pos(&self.sort, &self.ids) {
            Some(p) => table.sortable(p, clicked),
            None => table.header_clicks(clicked),
        }
    }

    /// The display row of data row `data` (None when it is not in the list).
    pub fn display(&self, data: Option<usize>) -> Option<usize> {
        data.and_then(|d| self.order.iter().position(|&x| x == d))
    }

    /// The data row shown at display row `shown`.
    pub fn data(&self, shown: usize) -> usize {
        self.order.get(shown).copied().unwrap_or(shown)
    }

    /// Stores a header click (`clicked`, a position in the ids) as the sort of table `id` when the column sorts.
    pub fn finish(&self, ctx: &Context, id: &str, clicked: Option<usize>) {
        if let Some(c) = clicked.and_then(|c| self.ids.get(c)) {
            if self.sortable.contains(c) {
                sort_clicked(ctx, id, &self.ids, clicked);
            }
        }
    }
}

/// True when a widget inside table `id` (as drawn on the last frame) has the keyboard focus or is dragged.
pub fn table_editing(ctx: &Context, id: &str) -> bool {
    let Some(area) = ctx.data(|d| d.get_temp::<Rect>(Id::new(("ui_kit_table_rect", id)))) else {
        return false;
    };
    let busy = [ctx.memory(|m| m.focused()), ctx.dragged_id()];
    busy.into_iter()
        .flatten()
        .any(|w| ctx.read_response(w).is_some_and(|r| area.contains_rect(r.rect)))
}

// ---- The common table: header, striped selectable rows, outline ----

/// Default height of a row of `Table` (px) and least width of one of its columns.
pub const TABLE_ROW_H: f32 = 22.0;
pub const TABLE_MIN_COL: f32 = 36.0;

/// A column of a `Table`: its title, its starting width, and `fixed` when it keeps that width (an eye or a
/// delete column). `min` is the least useful width (0 = taken from the title). The other columns start equally
/// wide (`width` is only the width of fixed ones); the last one that is not fixed takes the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Col {
    pub title: &'static str,
    pub width: f32,
    pub fixed: bool,
    pub min: f32,
    /// Starts `width` px wide (instead of an equal share of the room); see `Col::sized`.
    pub sized: bool,
}

impl Col {
    pub const fn new(title: &'static str, width: f32) -> Col {
        Col {
            title,
            width,
            fixed: false,
            min: 0.0,
            sized: false,
        }
    }

    pub const fn fixed(title: &'static str, width: f32) -> Col {
        Col {
            title,
            width,
            fixed: true,
            min: 0.0,
            sized: false,
        }
    }

    /// A column that starts `width` px wide (not dragged yet); the others start equally wide, and the last
    /// one that is not fixed takes the rest of the room.
    pub const fn sized(title: &'static str, width: f32) -> Col {
        Col {
            title,
            width,
            fixed: false,
            min: 0.0,
            sized: true,
        }
    }

    /// A least width for the column, when the title alone is too short a guide.
    pub const fn min(mut self, min: f32) -> Col {
        self.min = min;
        self
    }

    /// The least width of the column: fixed ones their width; the others the room of the title (plus the
    /// margin and a sort arrow) or `min`, never under `TABLE_MIN_COL`.
    pub fn min_width(&self) -> f32 {
        if self.fixed {
            return self.width;
        }
        (self.title.chars().count() as f32 * 7.2 + 24.0).max(self.min).max(TABLE_MIN_COL)
    }
}

/// The widths of the columns in a table `total` wide, given the widths the person dragged to (`stored`,
/// 0 or missing = not dragged). Fixed columns keep their width; the others are never under their minimum
/// (`Col::min_width`), start equally wide, and the last one that is not fixed fills what is left. When the
/// minimums do not fit in `total` the sum is wider than `total` (the table scrolls sideways).
pub fn column_widths(cols: &[Col], stored: &[f32], total: f32) -> Vec<f32> {
    let flex = cols.iter().rposition(|c| !c.fixed);
    let fixed_sum: f32 = cols.iter().filter(|c| c.fixed).map(|c| c.width).sum();
    let mut w: Vec<f32> = cols.iter().map(|c| if c.fixed { c.width } else { 0.0 }).collect();
    // equal share of the room left for the columns that were not dragged (water-filling above the minimums)
    let mut free: Vec<usize> = Vec::new();
    let mut room = total - fixed_sum;
    for (i, c) in cols.iter().enumerate() {
        if c.fixed {
            continue;
        }
        match stored.get(i).copied().filter(|v| *v > 0.0).or(c.sized.then_some(c.width)) {
            Some(v) if Some(i) != flex => {
                w[i] = v.max(c.min_width());
                room -= w[i];
            }
            _ => free.push(i),
        }
    }
    loop {
        let share = room / free.len().max(1) as f32;
        let Some(pos) = free.iter().position(|&i| cols[i].min_width() > share) else {
            break;
        };
        let i = free.remove(pos);
        w[i] = cols[i].min_width();
        room -= w[i];
    }
    let share = room / free.len().max(1) as f32;
    for &i in &free {
        w[i] = share;
    }
    if let Some(f) = flex {
        let others: f32 = w.iter().enumerate().filter(|(i, _)| *i != f).map(|(_, v)| *v).sum();
        w[f] = (total - others).max(cols[f].min_width());
    }
    w
}

/// Text of a cell, clipped to the cell.
pub fn cell_text(ui: &Ui, r: Rect, text: &str, color: Color32) {
    let p = ui.painter_at(r);
    p.text(
        pos2(r.left() + 6.0, r.center().y),
        Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(12.5),
        color,
    );
}

/// Padding of a header cell on both sides (px).
pub const HEAD_PAD: f32 = 6.0;
/// Width of the sort triangle (px); its height is `ARROW_H`.
const ARROW_W: f32 = 9.0;
const ARROW_H: f32 = 7.0;
/// Gap between the title and the sort triangle (px).
const ARROW_GAP: f32 = 4.0;

/// Where a header cell draws its title and its sort triangle. The triangle is right-aligned inside the cell,
/// `HEAD_PAD` from the right edge; the title is left-aligned from `HEAD_PAD` and stops before the triangle.
/// Without a triangle the title takes the whole cell less the padding.
pub fn header_parts(cell: Rect, arrow: bool) -> (Rect, Option<Rect>) {
    let inner = Rect::from_min_max(
        pos2(cell.left() + HEAD_PAD, cell.top()),
        pos2((cell.right() - HEAD_PAD).max(cell.left() + HEAD_PAD), cell.bottom()),
    );
    if !arrow {
        return (inner, None);
    }
    let ar_left = (inner.right() - ARROW_W).max(inner.left());
    let arrow_rect = Rect::from_min_max(pos2(ar_left, cell.top()), pos2(inner.right(), cell.bottom()));
    let title = Rect::from_min_max(inner.left_top(), pos2((ar_left - ARROW_GAP).max(inner.left()), inner.bottom()));
    (title, Some(arrow_rect))
}

/// The title cut to `max_w` px with an ellipsis at the end when it does not fit.
pub fn elide_title(ui: &Ui, text: &str, font: &egui::FontId, color: Color32, max_w: f32) -> String {
    let width = |s: &str| ui.fonts(|f| f.layout_no_wrap(s.to_string(), font.clone(), color).size().x);
    if width(text) <= max_w {
        return text.to_string();
    }
    let mut cut: Vec<char> = text.chars().collect();
    while !cut.is_empty() {
        cut.pop();
        let cand: String = cut.iter().collect::<String>() + "\u{2026}";
        if width(&cand) <= max_w {
            return cand;
        }
    }
    String::new()
}

/// Paints the sort triangle in `r`: up (▲) for ascending, down (▼) for descending. A painted shape, not a glyph.
pub fn paint_sort_arrow(ui: &Ui, r: Rect, desc: bool, color: Color32) {
    let c = r.center();
    let (hw, hh) = (ARROW_W / 2.0, ARROW_H / 2.0);
    let pts = if desc {
        vec![pos2(c.x - hw, c.y - hh), pos2(c.x + hw, c.y - hh), pos2(c.x, c.y + hh)]
    } else {
        vec![pos2(c.x - hw, c.y + hh), pos2(c.x + hw, c.y + hh), pos2(c.x, c.y - hh)]
    };
    ui.painter().add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

/// The area a widget placed in a cell takes.
pub fn cell_inner(r: Rect) -> Rect {
    r.shrink2(vec2(2.0, 1.0))
}

/// A child `Ui` laid out left to right and centred vertically inside a table cell (for widgets that are
/// not put with `ui.put`).
pub fn cell_ui(ui: &mut Ui, cell: Rect) -> Ui {
    let mut c = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cell_inner(cell))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    c.set_clip_rect(cell.intersect(ui.clip_rect()));
    c
}

/// The fewest rows a table without a fixed height draws: empty striped rows follow the real ones, so an empty table
/// still reads as a table.
pub const MIN_TABLE_ROWS: usize = 3;

/// The row slots a table draws: its `rows`, and without a fixed height at least `MIN_TABLE_ROWS` (a caller that
/// asks for more keeps its number).
pub fn row_slots(rows: usize, fixed: bool) -> usize {
    if fixed {
        rows
    } else {
        rows.max(MIN_TABLE_ROWS)
    }
}

/// Height of the scrolling body of a table whose whole height is `height` (None: it fits its row slots;
/// `max_body` caps it).
pub fn body_height(rows: usize, row_h: f32, height: Option<f32>, header: bool, max_body: Option<f32>) -> f32 {
    let head = if header { row_h + 6.0 } else { 6.0 };
    let h = height.map_or(row_slots(rows, false) as f32 * row_h, |h| (h - head).max(row_h * 2.0));
    max_body.map_or(h, |m| h.min(m))
}

/// A table: header with draggable separators, striped rows selected whole (the click anywhere in the row,
/// cells with fields included), an outline, optionally a fixed height that is filled with empty rows. The
/// cells are painted or filled by the caller; the widths are kept in the UI memory under `id`.
/// The column state and the definitions of an opted-in table (see `Table::columns`).
type ColsState<'a> = (&'a mut ColumnSet, &'a [ColumnDef]);

/// The text of a cell by (row, column id), for the double-click fit (see ).
type TextFit<'a> = &'a dyn Fn(usize, &str) -> String;
/// The owned columns and titles an opted-in table builds for one frame.
type Built = Option<(Vec<Col>, Vec<String>)>;

pub struct Table<'a> {
    id: &'a str,
    cols: &'a [Col],
    height: Option<f32>,
    max_body: Option<f32>,
    row_h: f32,
    header: bool,
    selectable: bool,
    sort: Option<(usize, bool)>,
    header_click: Option<&'a mut Option<usize>>,
    titles: Option<&'a [String]>,
    cols_state: Option<ColsState<'a>>,
    fit_text: Option<TextFit<'a>>,
    multi: Option<&'a mut Vec<usize>>,
}

/// What a click on a row of a multi-selection table does to the list of picked rows: a plain click picks only
/// that row, Ctrl/Cmd toggles it, Shift selects the rows from the last picked one to it.
pub fn pick_rows(list: &mut Vec<usize>, row: usize, toggle: bool, range: bool) {
    if range {
        let anchor = list.last().copied().unwrap_or(row);
        for r in anchor.min(row)..=anchor.max(row) {
            if !list.contains(&r) {
                list.push(r);
            }
        }
    } else if toggle {
        match list.iter().position(|&x| x == row) {
            Some(p) => {
                list.remove(p);
            }
            None => list.push(row),
        }
    } else {
        list.clear();
        list.push(row);
    }
}

impl<'a> Table<'a> {
    pub fn new(id: &'a str, cols: &'a [Col]) -> Self {
        Table {
            id,
            cols,
            height: None,
            max_body: None,
            row_h: TABLE_ROW_H,
            header: true,
            selectable: true,
            sort: None,
            header_click: None,
            titles: None,
            cols_state: None,
            fit_text: None,
            multi: None,
        }
    }
    /// Several rows selected: `rows` holds their positions (kept by the caller). A click picks one row, Ctrl or
    /// Cmd toggles it, Shift selects the rows from the last picked one to it (see `pick_rows`). A right click
    /// on an unselected row picks it alone. The table's `sel` is not used.
    pub fn multi_select(mut self, rows: &'a mut Vec<usize>) -> Self {
        self.multi = Some(rows);
        self
    }
    /// The whole height of the table, filled with empty rows (default: the height of the rows).
    pub fn height(mut self, h: f32) -> Self {
        self.height = Some(h);
        self
    }
    /// Cap of the height of the scrolling body (the table is shorter when its rows are fewer).
    pub fn max_body(mut self, h: f32) -> Self {
        self.max_body = Some(h);
        self
    }
    pub fn row_h(mut self, h: f32) -> Self {
        self.row_h = h;
        self
    }
    /// Shows a sort arrow on column `.0` (`.1` true = descending) and makes the titles clickable: the clicked
    /// column is put in `clicked`.
    pub fn sortable(mut self, sort: (usize, bool), clicked: &'a mut Option<usize>) -> Self {
        self.sort = Some(sort);
        self.header_click = Some(clicked);
        self
    }
    /// Makes the titles clickable without a sort arrow: the clicked column is put in `clicked`.
    pub fn header_clicks(mut self, clicked: &'a mut Option<usize>) -> Self {
        self.header_click = Some(clicked);
        self
    }
    /// Rows only stripe and highlight on hover, they are not selected.
    pub fn not_selectable(mut self) -> Self {
        self.selectable = false;
        self
    }

    /// Opts the table into the column features: the columns are those of `defs` (their titles and starting
    /// widths), arranged by `set` (saved by the caller, keyed by the table id). The person can drag a title
    /// to move the column, drag a separator to resize it (double-click a separator to fit its contents) and
    /// right-click the header for the column list (show or hide, reset). The cell callback's `col` is the
    /// position among the visible columns: `ColumnSet::visible_ids` gives their ids in that order.
    pub fn columns(mut self, set: &'a mut ColumnSet, defs: &'a [ColumnDef]) -> Self {
        self.cols_state = Some((set, defs));
        self
    }
    /// The text of a cell by (row, column id), for the double-click fit of a column (see `columns`); the
    /// column fits its title or its widest text.
    pub fn fit_text(mut self, text: &'a dyn Fn(usize, &str) -> String) -> Self {
        self.fit_text = Some(text);
        self
    }

    /// Draws it with `rows` rows. `sel` is the selected row (set when a row is clicked); `cell(ui, row, col,
    /// rect, selected)` fills one cell; `on_row(row, response)` sees the response of every row (double
    /// click, context menu). Returns true when the selection changed.
    pub fn show(
        self,
        ui: &mut Ui,
        rows: usize,
        sel: &mut Option<usize>,
        cell: &mut dyn FnMut(&mut Ui, usize, usize, Rect, bool),
        on_row: &mut dyn FnMut(usize, &egui::Response),
    ) -> bool {
        let Table {
            id,
            cols: plain_cols,
            height,
            max_body,
            row_h,
            header,
            selectable,
            sort,
            mut header_click,
            titles: plain_titles,
            cols_state,
            fit_text,
            mut multi,
        } = self;
        let wid = Id::new(("props_table_widths", id));
        // An opted-in table: its visible columns from the state, with the titles and starting widths of their
        // definitions (`built` owns them for the frame).
        let (mut set_opt, defs_opt, ids, built): (Option<&mut ColumnSet>, Option<&[ColumnDef]>, Vec<String>, Built) = match cols_state {
            Some((set, defs)) => {
                set.sync(defs);
                let ids: Vec<String> = set.visible().into_iter().filter(|i| defs.iter().any(|d| d.id == *i)).collect();
                let shown: Vec<&ColumnDef> = ids.iter().filter_map(|i| defs.iter().find(|d| d.id == *i)).collect();
                let cols_v: Vec<Col> = shown
                    .iter()
                    .map(|d| {
                        if d.locked {
                            Col::fixed("", d.width)
                        } else {
                            Col::sized("", d.width).min(d.title.chars().count() as f32 * 7.2 + 24.0)
                        }
                    })
                    .collect();
                let titles_v: Vec<String> = shown.iter().map(|d| d.title.clone()).collect();
                (Some(set), Some(defs), ids, Some((cols_v, titles_v)))
            }
            None => (None, None, Vec::new(), None),
        };
        let cols: &[Col] = match &built {
            Some((c, _)) => c,
            None => plain_cols,
        };
        let titles: Option<&[String]> = match &built {
            Some((_, t)) => Some(t.as_slice()),
            None => plain_titles,
        };
        let stored: Vec<f32> = match &set_opt {
            Some(set) => ids.iter().map(|i| set.width(i)).collect(),
            None => ui
                .data(|d| d.get_temp::<Vec<f32>>(wid))
                .or_else(|| plain_widths(ui.ctx(), id))
                .unwrap_or_default(),
        };
        let mut new = stored.clone();
        new.resize(cols.len(), 0.0);
        let mut moved = false;
        let mut changed = false;
        let body_h = body_height(rows, row_h, height, header, max_body);
        let fill_empty = height.is_some();
        // A table with a fixed height fills exactly that height (its frame and scroll area take the room given).
        let mut body = |ui: &mut Ui| {
            let framed = egui::Frame::default()
                .fill(pal::FIELD)
                .stroke(Stroke::new(1.0_f32, pal::BORDER))
                .inner_margin(egui::Margin::same(2))
                .show(ui, |ui| {
                    let avail = ui.available_width();
                    let w = column_widths(cols, &stored, avail - 2.0);
                    let total: f32 = w.iter().sum();
                    egui::ScrollArea::horizontal()
                        .id_salt(("props_table_h", id))
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                        .auto_shrink([false, !fill_empty])
                        .show(ui, |ui| {
                            if header {
                                let (hr, _) = ui.allocate_exact_size(vec2(total, row_h), Sense::hover());
                                ui.painter().rect_filled(hr, 0.0, pal::PANEL_TITLE);
                                let flex = cols.iter().rposition(|c| !c.fixed);
                                let font = egui::TextStyle::Body.resolve(ui.style());
                                let strong = ui.visuals().strong_text_color();
                                let n = cols.len();
                                let mut lefts = Vec::with_capacity(n);
                                let mut acc = hr.left();
                                for wk in &w {
                                    lefts.push(acc);
                                    acc += wk;
                                }
                                // Column drag: the column being dragged (kept in the UI memory) and the slot it would drop to.
                                let drag_id = Id::new(("props_table_colmove", id));
                                let dragging: Option<usize> = if set_opt.is_some() { ui.data(|d| d.get_temp::<usize>(drag_id)) } else { None };
                                let pointer_x = ui.input(|i| i.pointer.interact_pos()).map(|p| p.x);
                                let drop_at = match (dragging, pointer_x) {
                                    (Some(_), Some(px)) => Some((0..n).filter(|&j| lefts[j] + w[j] / 2.0 < px).count()),
                                    _ => None,
                                };
                                let mut x = hr.left();
                                for (i, c) in cols.iter().enumerate() {
                                    let cr = Rect::from_min_size(pos2(x, hr.top()), vec2(w[i], row_h));
                                    // The sort triangle (right-aligned) only on the sorted column; the title is elided before it.
                                    let arrow = match sort {
                                        Some((s, desc)) if s == i => Some(desc),
                                        _ => None,
                                    };
                                    let (title_r, arrow_r) = header_parts(Rect::from_min_size(pos2(x, hr.top()), vec2(w[i], row_h)), arrow.is_some());
                                    let full = titles.and_then(|t| t.get(i)).map_or(c.title, String::as_str);
                                    let shown = elide_title(ui, full, &font, strong, title_r.width());
                                    ui.painter().with_clip_rect(title_r.intersect(ui.clip_rect())).text(
                                        pos2(title_r.left(), hr.center().y),
                                        Align2::LEFT_CENTER,
                                        shown,
                                        font.clone(),
                                        strong,
                                    );
                                    if let (Some(ar), Some(desc)) = (arrow_r, arrow) {
                                        paint_sort_arrow(ui, ar, desc, strong);
                                    }
                                    if set_opt.is_some() {
                                        // A locked column (fixed) neither sorts nor moves; its header still opens the list.
                                        let sense = if c.fixed { Sense::click() } else { Sense::click_and_drag() };
                                        let resp = ui.interact(cr.shrink2(vec2(4.0, 0.0)), Id::new(("props_table_title", id, i)), sense);
                                        if resp.clicked() && !c.fixed {
                                            if let Some(hc) = header_click.as_deref_mut() {
                                                *hc = Some(i);
                                            }
                                        }
                                        if resp.drag_started() {
                                            ui.data_mut(|d| d.insert_temp(drag_id, i));
                                        }
                                        if resp.drag_stopped() && dragging == Some(i) {
                                            ui.data_mut(|d| d.remove::<usize>(drag_id));
                                            if let (Some(to), Some(set)) = (drop_at, set_opt.as_deref_mut()) {
                                                set.move_visible(i, to);
                                            }
                                        }
                                        if let (Some(set), Some(defs)) = (set_opt.as_deref_mut(), defs_opt) {
                                            resp.context_menu(|ui| column_popup(ui, set, defs));
                                        }
                                    } else if let Some(hc) = header_click.as_deref_mut() {
                                        if ui
                                            .interact(cr.shrink2(vec2(4.0, 0.0)), Id::new(("props_table_title", id, i)), Sense::click())
                                            .clicked()
                                        {
                                            *hc = Some(i);
                                        }
                                    }
                                    x += w[i];
                                    if !c.fixed && Some(i) != flex {
                                        let sep = Rect::from_center_size(pos2(x, hr.center().y), vec2(7.0, row_h));
                                        let r = ui.interact(sep, Id::new(("props_table_sep", id, i)), Sense::click_and_drag());
                                        if r.hovered() || r.dragged() {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                                        }
                                        if r.dragged() {
                                            new[i] = (w[i] + r.drag_delta().x).max(TABLE_MIN_COL);
                                            moved = true;
                                            if let Some(set) = set_opt.as_deref_mut() {
                                                set.set_width(&ids[i], new[i]);
                                            }
                                        }
                                        // Double-click: the column fits its title or its widest cell.
                                        if r.double_clicked() {
                                            if let Some(set) = set_opt.as_deref_mut() {
                                                let title = titles.and_then(|t| t.get(i)).map_or(c.title, String::as_str);
                                                let mut want = text_fit(ui, title) + 12.0;
                                                if let Some(text) = fit_text {
                                                    for row in 0..rows {
                                                        want = want.max(text_fit(ui, &text(row, &ids[i])));
                                                    }
                                                }
                                                set.set_width(&ids[i], want.max(TABLE_MIN_COL));
                                                moved = true;
                                                new[i] = want.max(TABLE_MIN_COL);
                                            }
                                        }
                                        let col = if r.hovered() || r.dragged() { pal::ACCENT } else { pal::PANEL_LINE };
                                        ui.painter()
                                            .line_segment([pos2(x, hr.top() + 3.0), pos2(x, hr.bottom() - 3.0)], Stroke::new(1.0_f32, col));
                                    }
                                }
                                if let (Some(_), Some(t)) = (dragging, drop_at) {
                                    let from = dragging.unwrap_or(0);
                                    if t != from && t != from + 1 {
                                        let lx = if t < n { lefts[t] } else { hr.right() };
                                        ui.painter()
                                            .line_segment([pos2(lx, hr.top()), pos2(lx, hr.bottom())], Stroke::new(2.0_f32, pal::ACCENT));
                                    }
                                }
                            }
                            egui::ScrollArea::vertical()
                                .id_salt(("props_table_rows", id))
                                .max_height(body_h)
                                .auto_shrink([true, true])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    let drawn = if fill_empty {
                                        rows.max((body_h / row_h).ceil() as usize)
                                    } else {
                                        row_slots(rows, false)
                                    };
                                    for n in 0..drawn {
                                        let (rr, resp) = ui.allocate_exact_size(vec2(total, row_h), Sense::click());
                                        let real = n < rows;
                                        let selected = real
                                            && selectable
                                            && match multi.as_deref() {
                                                Some(m) => m.contains(&n),
                                                None => *sel == Some(n),
                                            };
                                        let fill = if selected {
                                            pal::SEL
                                        } else if real && resp.hovered() {
                                            pal::HOVER
                                        } else if n % 2 == 1 {
                                            Color32::from_rgb(0x2b, 0x2b, 0x2b)
                                        } else {
                                            Color32::TRANSPARENT
                                        };
                                        ui.painter().rect_filled(rr, 0.0, fill);
                                        if !real {
                                            continue;
                                        }
                                        let mut x = rr.left();
                                        for (k, wk) in w.iter().enumerate() {
                                            cell(ui, n, k, Rect::from_min_size(pos2(x, rr.top()), vec2(*wk, row_h)), selected);
                                            x += wk;
                                        }
                                        on_row(n, &resp);
                                        let secondary = resp.secondary_clicked();
                                        let primary = ui.input(|i| i.pointer.primary_pressed()) && ui.rect_contains_pointer(rr);
                                        if selectable && (secondary || primary) {
                                            match multi.as_deref_mut() {
                                                Some(m) => {
                                                    // a right click on a picked row keeps the picked rows (its menu acts on them)
                                                    if !(secondary && m.contains(&n)) {
                                                        let (toggle, range) = ui.input(|i| (i.modifiers.command || i.modifiers.ctrl, i.modifiers.shift));
                                                        pick_rows(m, n, toggle, range);
                                                        changed = true;
                                                    }
                                                }
                                                None => {
                                                    if *sel != Some(n) {
                                                        *sel = Some(n);
                                                        changed = true;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                });
                        });
                });
            // Where the table is, for `table_editing` on the next frame.
            ui.data_mut(|d| d.insert_temp(Id::new(("ui_kit_table_rect", id)), framed.response.rect));
        };
        match height {
            Some(h) => {
                ui.allocate_ui(vec2(ui.available_width(), h), |ui| body(ui));
            }
            None => body(ui),
        }
        if set_opt.is_none() {
            if moved && new != stored {
                ui.data_mut(|d| d.insert_temp(wid, new.clone()));
            }
            plain_widths_release(ui, id, &new, moved);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_columns_stay_shown_and_blank_titles_lock() {
        let defs = [
            ColumnDef::new("name", "Name", true, 100.0),
            ColumnDef::new("on", "On", true, 40.0).locked(),
            ColumnDef::new("remove", "", true, 26.0),
        ];
        assert!(!defs[0].locked && defs[1].locked && defs[2].locked);
        // a saved state that hid the locked columns: they come back
        let mut set = ColumnSet {
            order: vec!["name".into(), "on".into(), "remove".into()],
            hidden: vec!["on".into(), "remove".into()],
            widths: vec![],
        };
        assert_eq!(set.visible_ids(&defs), ["name", "on", "remove"]);
    }

    #[test]
    fn a_state_keyed_by_titles_moves_to_the_ids() {
        let defs = [
            ColumnDef::new("pad_count", "Pad Count", true, 100.0),
            ColumnDef::new("name", "Name", true, 100.0),
        ];
        let mut set = ColumnSet {
            order: vec!["Name".into(), "Pad Count".into()],
            hidden: vec!["Pad Count".into()],
            widths: vec![("Name".into(), 80.0)],
        };
        set.sync(&defs);
        assert_eq!(set.order, ["name", "pad_count"]);
        assert_eq!(set.hidden, ["pad_count"]);
        assert_eq!(set.width("name"), 80.0);
    }

    #[test]
    fn the_rows_keep_their_order_while_a_cell_is_edited() {
        let ctx = Context::default();
        let ids: Vec<String> = vec!["v".into()];
        sort_set(&ctx, "freeze_t", Some(("v".into(), false)));
        let vals = [3.0, 1.0, 2.0];
        let o = ListOrder::new(&ctx, "freeze_t", &ids, 3, &["v"], |i, _| SortVal::Num(vals[i]));
        assert_eq!(o.order, [1, 2, 0]);
        // nothing is edited: a changed value sorts again
        let vals = [0.0, 1.0, 2.0];
        let o = ListOrder::new(&ctx, "freeze_t", &ids, 3, &["v"], |i, _| SortVal::Num(vals[i]));
        assert_eq!(o.order, [0, 1, 2]);
        assert!(!table_editing(&ctx, "freeze_t"), "no table drawn, nothing edited");
    }

    #[test]
    fn combo_width_follows_the_cell_and_has_a_floor() {
        assert_eq!(combo_width(160.0), 158.0);
        assert_eq!(combo_width(160.0), combo_width(160.0));
        assert_eq!(combo_width(10.0), 24.0);
    }

    #[test]
    fn resizing_a_column_changes_only_that_column_and_stops_at_the_minimum() {
        let mut w = [30.0, 100.0, 80.0];
        assert!(resize_col(&mut w, 1, 25.0));
        assert_eq!(w, [30.0, 125.0, 80.0]);
        assert!(resize_col(&mut w, 2, -500.0));
        assert_eq!(w[2], MIN_COL);
        assert!(!resize_col(&mut w, 2, -5.0), "already at the minimum");
        assert!(!resize_col(&mut w, 9, 5.0), "no such column");
    }

    #[test]
    fn stored_widths_are_kept_and_the_lead_columns_are_shared() {
        let ctx = Context::default();
        let (a, b, sh) = ("a", "b", Id::new("sh"));
        // nothing stored: the defaults
        assert_eq!(load_widths(&ctx, a, sh, &[30.0, 100.0, 60.0], 2), vec![30.0, 100.0, 60.0]);
        ctx.data_mut(|d| {
            d.insert_temp(Id::new(a), vec![30.0_f32, 140.0, 70.0]);
            d.insert_temp(sh, vec![30.0_f32, 140.0]);
        });
        assert_eq!(load_widths(&ctx, a, sh, &[30.0, 100.0, 60.0], 2), vec![30.0, 140.0, 70.0]);
        // another table: its own columns from the defaults, the lead ones shared
        assert_eq!(load_widths(&ctx, b, sh, &[30.0, 100.0, 60.0, 50.0], 2), vec![30.0, 140.0, 60.0, 50.0]);
        // more columns than stored: the new ones take their defaults
        assert_eq!(load_widths(&ctx, a, sh, &[30.0, 100.0, 60.0, 50.0], 2), vec![30.0, 140.0, 70.0, 50.0]);
    }
    const COLS: [Col; 3] = [Col::new("Name", 100.0), Col::new("Value", 100.0), Col::fixed("", 26.0)];

    #[test]
    fn plain_columns_start_equally_wide_and_fill_the_width() {
        let w = column_widths(&COLS, &[], 326.0);
        assert_eq!(w, vec![150.0, 150.0, 26.0]);
        assert_eq!(w.iter().sum::<f32>(), 326.0);
    }

    #[test]
    fn a_dragged_width_is_kept_and_the_last_column_takes_the_rest() {
        let w = column_widths(&COLS, &[200.0, 0.0, 0.0], 326.0);
        assert_eq!(w, vec![200.0, 100.0, 26.0]);
        let w = column_widths(&COLS, &[10.0, 0.0, 0.0], 326.0);
        assert_eq!(w[0], COLS[0].min_width(), "not narrower than the title needs");
    }

    #[test]
    fn narrow_room_keeps_the_minimums_and_the_table_scrolls() {
        let cols = [
            Col::new("Name", 0.0),
            Col::new("Category", 0.0),
            Col::new("Description", 0.0),
            Col::fixed("", 26.0),
        ];
        let w = column_widths(&cols, &[], 100.0);
        for (c, v) in cols.iter().zip(&w) {
            assert!(*v >= c.min_width(), "{} keeps its minimum", c.title);
        }
        assert!(w.iter().sum::<f32>() > 100.0, "wider than the room: it scrolls");
    }

    #[test]
    fn wide_columns_get_their_minimum_before_the_equal_share() {
        let cols = [Col::new("A", 0.0), Col::new("B", 0.0).min(200.0), Col::new("C", 0.0)];
        let w = column_widths(&cols, &[], 400.0);
        assert_eq!(w[1], 200.0);
        assert_eq!(w[0], 100.0);
        assert_eq!(w.iter().sum::<f32>(), 400.0);
    }

    #[test]
    fn a_table_without_a_fixed_height_draws_at_least_three_rows() {
        assert_eq!(row_slots(0, false), 3);
        assert_eq!(row_slots(1, false), 3);
        assert_eq!(row_slots(5, false), 5, "a caller asking for more keeps its number");
        assert_eq!(row_slots(0, true), 0, "a fixed height is filled by the caller's choice");
    }

    #[test]
    fn body_height_fits_rows_or_fills_the_height() {
        assert_eq!(body_height(5, 22.0, None, true, None), 110.0);
        assert_eq!(body_height(0, 22.0, None, true, None), 66.0, "three empty rows");
        assert_eq!(body_height(50, 22.0, None, true, Some(180.0)), 180.0);
        assert_eq!(body_height(3, 22.0, Some(300.0), true, None), 300.0 - 28.0);
        assert_eq!(body_height(3, 22.0, Some(300.0), false, None), 294.0);
        assert_eq!(body_height(3, 22.0, Some(20.0), true, None), 44.0, "never under two rows");
    }
}

#[cfg(test)]
mod sized_tests {
    use super::*;

    #[test]
    fn a_sized_column_starts_at_its_width_and_the_last_one_takes_the_rest() {
        let cols = [
            Col::fixed("On", 44.0),
            Col::sized("Type", 170.0),
            Col::sized("Variant", 130.0),
            Col::new("Name", 240.0),
        ];
        let w = column_widths(&cols, &[], 600.0);
        assert_eq!(w[0], 44.0);
        assert_eq!(w[1], 170.0, "Type starts at its width");
        assert_eq!(w[2], 130.0, "Variant starts at its width");
        assert!((w[3] - 256.0).abs() < 0.01, "Name takes the rest: {w:?}");
        let dragged = column_widths(&cols, &[0.0, 200.0, 0.0, 0.0], 600.0);
        assert_eq!(dragged[1], 200.0, "a dragged width is kept");
    }

    #[test]
    fn columns_that_are_not_sized_still_share_the_room_as_before() {
        let cols = [Col::new("A", 100.0), Col::new("B", 100.0)];
        let w = column_widths(&cols, &[], 400.0);
        assert!((w[0] - 200.0).abs() < 0.01 && (w[1] - 200.0).abs() < 0.01, "{w:?}");
    }
}

#[cfg(test)]
mod column_set_tests {
    use super::*;

    const ALL: [&str; 4] = ["name", "description", "footprint", "part"];

    #[test]
    fn header_title_never_overlaps_the_sort_arrow() {
        let cell = Rect::from_min_size(pos2(10.0, 0.0), vec2(120.0, ROW_H));
        // Unsorted: no arrow, the title takes the cell less the padding.
        let (t, a) = header_parts(cell, false);
        assert!(a.is_none());
        assert_eq!(t.left(), cell.left() + HEAD_PAD);
        assert_eq!(t.right(), cell.right() - HEAD_PAD);
        // Sorted: the arrow sits right-aligned with the padding, and the title stops before it.
        let (t, a) = header_parts(cell, true);
        let a = a.expect("an arrow");
        assert_eq!(a.right(), cell.right() - HEAD_PAD);
        assert!(a.width() > 0.0 && a.width() <= 12.0);
        assert!(t.right() <= a.left(), "title {t:?} overlaps arrow {a:?}");
        assert_eq!(t.left(), cell.left() + HEAD_PAD);
        // A narrow cell keeps the same rule.
        let narrow = Rect::from_min_size(pos2(0.0, 0.0), vec2(20.0, ROW_H));
        let (t, a) = header_parts(narrow, true);
        assert!(t.right() <= a.unwrap().left());
    }

    fn set() -> ColumnSet {
        ColumnSet::with_defaults(&ALL, &["name", "description", "footprint"])
    }

    #[test]
    fn defaults_show_the_named_columns_in_order() {
        let s = set();
        assert_eq!(s.visible(), vec!["name", "description", "footprint"]);
        assert!(!s.is_shown("part"));
        assert!(s.knows("part"));
    }

    #[test]
    fn moving_a_column_puts_it_before_the_target_slot() {
        let mut s = set();
        assert!(s.move_visible(0, 2), "name goes before footprint");
        assert_eq!(s.visible(), vec!["description", "name", "footprint"]);
        assert!(s.move_visible(2, 0), "footprint goes to the front");
        assert_eq!(s.visible(), vec!["footprint", "description", "name"]);
        assert!(s.move_visible(0, 3), "to the end");
        assert_eq!(s.visible(), vec!["description", "name", "footprint"]);
        assert!(!s.move_visible(1, 1) && !s.move_visible(1, 2), "dropping in place does nothing");
        assert!(!s.move_visible(5, 0), "no such column");
    }

    #[test]
    fn hidden_columns_keep_their_places_when_others_move() {
        let mut s = set();
        s.set_shown("description", false);
        s.add_known("part");
        s.set_shown("part", true);
        assert_eq!(s.visible(), vec!["name", "footprint", "part"]);
        assert!(s.move_visible(2, 0));
        assert_eq!(s.visible(), vec!["part", "name", "footprint"]);
        assert!(!s.is_shown("description"), "still hidden");
    }

    #[test]
    fn adding_and_removing_columns() {
        let mut s = set();
        assert!(s.set_shown("part", true));
        assert_eq!(s.visible().last().map(String::as_str), Some("part"));
        assert!(s.set_shown("description", false));
        assert!(!s.is_shown("description"));
        assert!(s.set_shown("description", false), "already hidden is fine");
        assert!(!s.set_shown("nothing", true), "unknown columns are refused");
    }

    #[test]
    fn the_last_shown_column_cannot_be_removed() {
        let mut s = ColumnSet::with_defaults(&ALL, &["name"]);
        assert!(!s.set_shown("name", false));
        assert!(s.is_shown("name"));
    }

    #[test]
    fn new_parameter_columns_start_hidden_and_come_last() {
        let mut s = set();
        assert!(s.add_known("param:Part Number"));
        assert!(!s.add_known("param:Part Number"), "known once");
        assert!(!s.is_shown("param:Part Number"));
        assert_eq!(s.order.last().map(String::as_str), Some("param:Part Number"));
    }

    #[test]
    fn widths_are_kept_by_id_and_reset_clears_everything() {
        let mut s = set();
        assert_eq!(s.width("name"), 0.0);
        s.set_width("name", 140.0);
        s.set_width("name", 150.0);
        assert_eq!(s.width("name"), 150.0);
        assert_eq!(s.widths.len(), 1);
        s.move_visible(0, 3);
        assert_eq!(s.width("name"), 150.0, "a move keeps the width");
        let defs = [
            ColumnDef::new("name", "Name", true, 100.0),
            ColumnDef::new("description", "Description", true, 100.0),
            ColumnDef::new("footprint", "Footprint", true, 100.0),
            ColumnDef::new("part", "Part", false, 100.0),
        ];
        s.reset_to(&defs);
        assert_eq!(s, set(), "reset gives back the defaults");
    }

    #[test]
    fn new_columns_are_added_from_their_definitions() {
        let defs = [
            ColumnDef::new("name", "Name", true, 100.0),
            ColumnDef::new("value", "Value", true, 90.0),
            ColumnDef::new("param:Voltage", "Voltage", false, 120.0),
        ];
        let mut s = ColumnSet::default();
        assert_eq!(s.visible_ids(&defs), vec!["name", "value"], "shown as defined, the parameter hidden");
        assert!(s.knows("param:Voltage"));
        // a column that vanishes from the definitions keeps its place in the state but is not drawn
        let fewer = [ColumnDef::new("name", "Name", true, 100.0)];
        assert_eq!(s.visible_ids(&fewer), vec!["name"]);
        assert!(s.knows("value"));
    }

    #[test]
    fn a_table_always_keeps_one_column_drawn() {
        let defs = [ColumnDef::new("name", "Name", false, 100.0), ColumnDef::new("part", "Part", false, 100.0)];
        let mut s = ColumnSet::default();
        assert_eq!(s.visible_ids(&defs), vec!["name"], "the first column is drawn when none is shown");
        assert!(!s.set_shown("name", false), "the last shown column is refused");
    }

    #[test]
    fn the_saved_state_of_several_tables_round_trips_by_id() {
        let mut map: std::collections::HashMap<String, ColumnSet> = std::collections::HashMap::new();
        let defs = [ColumnDef::new("name", "Name", true, 100.0), ColumnDef::new("qty", "Quantity", true, 80.0)];
        table_state(&mut map, "bom").visible_ids(&defs);
        table_state(&mut map, "bom").set_width("qty", 140.0);
        table_state(&mut map, "messages").visible_ids(&defs[..1]);
        let json = serde_json::to_string(&map).unwrap();
        let back: std::collections::HashMap<String, ColumnSet> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, map);
        assert_eq!(back["bom"].width("qty"), 140.0);
        assert!(back.get("missing").is_none());
    }

    #[test]
    fn a_reorder_by_drag_is_kept_for_the_next_frame() {
        let defs = [
            ColumnDef::new("a", "A", true, 80.0),
            ColumnDef::new("b", "B", true, 80.0),
            ColumnDef::new("c", "C", true, 80.0),
        ];
        let mut s = ColumnSet::default();
        s.visible_ids(&defs);
        assert!(s.move_visible(0, 3));
        assert_eq!(s.visible_ids(&defs), vec!["b", "c", "a"]);
    }

    #[test]
    fn column_set_round_trips_through_serde() {
        let mut s = set();
        s.add_known("param:Manufacturer");
        s.set_width("description", 210.0);
        let back: ColumnSet = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        let empty: ColumnSet = serde_json::from_str("{}").unwrap();
        assert!(empty.order.is_empty() && empty.visible().is_empty());
    }
}

#[cfg(test)]
mod sort_and_width_tests {
    use super::*;
    use std::cmp::Ordering::{Equal, Greater, Less};

    #[test]
    fn natural_order_compares_digit_runs_by_their_value() {
        assert_eq!(natural_cmp("R2", "R10"), Less, "R2 comes before R10");
        assert_eq!(natural_cmp("R10", "R2"), Greater);
        assert_eq!(natural_cmp("U1A", "U1B"), Less);
        assert_eq!(natural_cmp("Net 9", "Net 10"), Less);
        assert_eq!(natural_cmp("C100", "C99"), Greater);
        assert_eq!(natural_cmp("R2", "R2"), Equal);
        assert_eq!(natural_cmp("", "A"), Less, "the shorter text first");
        // letters ignore case when they differ; the raw texts settle a tie so the order is total
        assert_eq!(natural_cmp("abc", "ABD"), Less);
        assert_ne!(natural_cmp("r2", "R2"), Equal);
    }

    #[test]
    fn sort_rows_orders_text_naturally_and_numbers_by_value() {
        let keys = ["R10", "R2", "R1"];
        let mut order = vec![0, 1, 2];
        sort_rows(&mut order, false, |r| SortVal::Text(keys[r].to_string()));
        assert_eq!(order, vec![2, 1, 0]);
        sort_rows(&mut order, true, |r| SortVal::Text(keys[r].to_string()));
        assert_eq!(order, vec![0, 1, 2], "descending");
        let qty = [10.0, 9.0, 100.0];
        let mut order = vec![0, 1, 2];
        sort_rows(&mut order, false, |r| SortVal::Num(qty[r]));
        assert_eq!(order, vec![1, 0, 2]);
    }

    #[test]
    fn a_header_click_sorts_ascending_then_flips() {
        assert_eq!(next_sort_key(None, "b"), ("b".to_string(), false));
        let asc = ("b".to_string(), false);
        assert_eq!(next_sort_key(Some(&asc), "b"), ("b".to_string(), true));
        assert_eq!(next_sort_key(Some(&asc), "a"), ("a".to_string(), false), "another column starts ascending");
    }

    #[test]
    fn sort_clicked_keeps_the_sort_per_table_in_the_ui_memory() {
        let ctx = Context::default();
        let keys = vec!["Name".to_string(), "Value".to_string()];
        assert!(sort_clicked(&ctx, "sort_test", &keys, Some(1)), "the first click changes the sort");
        assert_eq!(sort_get(&ctx, "sort_test"), Some(("Value".to_string(), false)));
        assert!(sort_clicked(&ctx, "sort_test", &keys, Some(1)));
        assert_eq!(sort_get(&ctx, "sort_test"), Some(("Value".to_string(), true)));
        assert_eq!(sort_get(&ctx, "other_table"), None, "tables keep their own sort");
        assert!(!sort_clicked(&ctx, "sort_test", &keys, None), "no click, no change");
        assert_eq!(sort_pos(&sort_get(&ctx, "sort_test"), &keys), Some((1, true)));
    }

    #[test]
    fn saved_widths_of_a_plain_table_are_seen_by_the_table() {
        let ctx = Context::default();
        assert_eq!(plain_widths(&ctx, "plain_table"), None, "nothing saved yet");
        let mut saved = WidthMap::new();
        saved.insert("plain_table".to_string(), vec![0.0, 140.0, 60.0]);
        seed_plain_widths(&ctx, &saved);
        assert_eq!(plain_widths(&ctx, "plain_table"), Some(vec![0.0, 140.0, 60.0]));
        assert_eq!(plain_widths(&ctx, "other"), None);
        // a width kept in the table's own memory is what load_widths reads first
        let loaded = load_widths(&ctx, "plain_table", Id::new("shared"), &[30.0, 100.0, 90.0], 0);
        assert_eq!(loaded, vec![30.0, 140.0, 60.0]);
    }

    #[test]
    fn column_states_queued_by_a_table_come_back_once() {
        let ctx = Context::default();
        let mut saved = ColumnMap::new();
        saved.insert("q_table".to_string(), ColumnSet::with_defaults(&["a", "b"], &["a"]));
        seed_column_sets(&ctx, &saved);
        assert_eq!(seeded_column_set(&ctx, "q_table").visible(), vec!["a"]);
        let mut changed = seeded_column_set(&ctx, "q_table");
        changed.set_shown("b", true);
        queue_column_set(&ctx, "q_table", changed.clone());
        let taken = take_column_sets(&ctx);
        assert_eq!(taken.get("q_table"), Some(&changed));
        assert!(take_column_sets(&ctx).is_empty(), "taken once");
    }
}
