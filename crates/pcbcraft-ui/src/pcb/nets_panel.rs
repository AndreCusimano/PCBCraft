//! "Nets" mode of the PCB panel: a table of every net of the board with its class, differential
//! pair, connection status, routed length, track width and current limit (`board::net_info`).
//!
//! The rows are computed once per board edit (`NetsView::refresh`, keyed by `PcbState::edit_gen`), not on
//! every frame. A row click highlights the net on the board and zooms to it (`focus_rect`).

use super::{highlight, PcbSel, PcbState};
use crate::board::net_info::{net_rows, NetRow, NetStatus};
use crate::model::{NetId, Pcb};
use crate::ui_kit::table::{cell_text, columns_release, natural_cmp, queue_column_set, seeded_column_set, ColumnDef, Table, TABLE_ROW_H};
use crate::ui_kit::{self, pal};
use eframe::egui::Id;
use eframe::egui::{Color32, Rect, Ui};

/// Rows the table shows at least, however few nets there are.
const MIN_ROWS: f32 = 10.0;

/// Which nets the table lists.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum NetsFilter {
    #[default]
    All,
    /// Nets of a differential pair.
    Diff,
    /// Nets of one net class.
    Class(String),
}

/// State of the PCB panel's Nets table: the filter and search, the sort, and the cached rows.
#[derive(Default)]
pub struct NetsView {
    pub filter: NetsFilter,
    pub find: String,
    /// Sort field (see `field_of`: 0 net, 1 class, 2 pair, 3 status, 4 length, 5 width, 6 current) and the
    /// descending flag.
    pub sort: (usize, bool),
    /// Nets picked in the table, in the order they were picked (the last one is the primary net, the
    /// one in `PcbState::highlight_net`). Ctrl/Cmd+click toggles, Shift+click picks a range.
    pub picked: Vec<NetId>,
    gen: Option<u64>,
    rows: Vec<NetRow>,
}

impl NetsView {
    /// Recomputes the rows when the board changed since the last call (`gen` = `PcbState::edit_gen`).
    pub fn refresh(&mut self, pcb: &Pcb, gen: u64) {
        if self.gen != Some(gen) {
            self.rows = net_rows(pcb);
            self.gen = Some(gen);
        }
    }

    /// The row of net `net`, from the last `refresh`.
    pub fn row(&self, net: NetId) -> Option<&NetRow> {
        self.rows.iter().find(|r| r.net == net)
    }

    /// Indices into the rows that pass the filter and the search, in the sort order.
    fn visible(&self) -> Vec<usize> {
        let q = self.find.trim().to_ascii_lowercase();
        let mut out: Vec<usize> = (0..self.rows.len())
            .filter(|&i| {
                let r = &self.rows[i];
                let kind = match &self.filter {
                    NetsFilter::All => true,
                    NetsFilter::Diff => r.pair.is_some(),
                    NetsFilter::Class(c) => r.class == *c,
                };
                let text = q.is_empty()
                    || r.name.to_ascii_lowercase().contains(&q)
                    || r.class.to_ascii_lowercase().contains(&q)
                    || r.pair.as_ref().is_some_and(|(p, _)| p.to_ascii_lowercase().contains(&q));
                kind && text
            })
            .collect();
        let (field, desc) = self.sort;
        out.sort_by(|&a, &b| {
            let (x, y) = (&self.rows[a], &self.rows[b]);
            let ord = match field {
                1 => x.class.cmp(&y.class),
                2 => pair_key(x).cmp(&pair_key(y)),
                3 => status_rank(x.status).cmp(&status_rank(y.status)),
                4 => length_key(x).total_cmp(&length_key(y)),
                5 => x.width.0.cmp(&y.width.0),
                6 => x.current_a.total_cmp(&y.current_a),
                _ => natural_cmp(&x.name, &y.name),
            };
            let ord = if desc { ord.reverse() } else { ord };
            ord.then_with(|| x.name.cmp(&y.name))
        });
        out
    }
}

/// The columns of the table, in their first order: the figures first (the PCB panel is narrow; Class and Pair
/// are reached by scrolling). The Pair column is the last one, so it takes the rest of the width.
fn column_defs() -> [ColumnDef; 7] {
    [
        ColumnDef::new("net", "Net", true, 84.0),
        ColumnDef::new("status", "Status", true, 76.0),
        ColumnDef::new("length", "Length", true, 64.0),
        ColumnDef::new("width", "Width", true, 54.0),
        ColumnDef::new("current", "I max", true, 54.0),
        ColumnDef::new("class", "Class", true, 64.0),
        ColumnDef::new("pair", "Pair", true, 60.0),
    ]
}

/// The field a column shows: 0 net, 1 class, 2 pair, 3 status, 4 length, 5 width, 6 current.
fn field_of(id: &str) -> usize {
    match id {
        "class" => 1,
        "pair" => 2,
        "status" => 3,
        "length" => 4,
        "width" => 5,
        "current" => 6,
        _ => 0,
    }
}

fn pair_key(r: &NetRow) -> (String, bool) {
    r.pair.clone().map_or((String::new(), false), |(n, p)| (n, !p))
}

/// Unrouted nets sort below every routed length.
fn length_key(r: &NetRow) -> f64 {
    if matches!(r.status, NetStatus::Unrouted) {
        -1.0
    } else {
        r.length.total_mm
    }
}

/// Unrouted first, then partial, routed, and nets with no connections last.
fn status_rank(s: NetStatus) -> u8 {
    match s {
        NetStatus::Unrouted => 0,
        NetStatus::Partial { .. } => 1,
        NetStatus::Routed => 2,
        NetStatus::NoConnections => 3,
    }
}

/// Status text of the table.
pub fn status_text(s: NetStatus) -> String {
    match s {
        NetStatus::Routed => "Routed".into(),
        NetStatus::Partial { done, total } => format!("Partial {done}/{total}"),
        NetStatus::Unrouted => "Unrouted".into(),
        NetStatus::NoConnections => "-".into(),
    }
}

fn status_colour(s: NetStatus) -> Color32 {
    match s {
        NetStatus::Routed => Color32::from_rgb(0x7c, 0xc4, 0x8a),
        NetStatus::Partial { .. } => Color32::from_rgb(0xe0, 0xb0, 0x50),
        NetStatus::Unrouted => Color32::from_rgb(0xe0, 0x7a, 0x7a),
        NetStatus::NoConnections => pal::WEAK,
    }
}

/// Label of the filter combo.
fn filter_label(f: &NetsFilter) -> String {
    match f {
        NetsFilter::All => "All".into(),
        NetsFilter::Diff => "Differential pairs".into(),
        NetsFilter::Class(c) => format!("Class: {c}"),
    }
}

/// Positions in `order` (the nets the table shows, in row order) of the picked nets, in picking order. Picked
/// nets that the filter or the search hides have no position.
pub fn picked_positions(picked: &[NetId], order: &[NetId]) -> Vec<usize> {
    picked.iter().filter_map(|n| order.iter().position(|o| o == n)).collect()
}

/// The picked nets after the table reported `positions` (in picking order) for the rows `order`. Picked nets the
/// table does not show are kept first, unchanged.
pub fn picked_after(picked: &[NetId], order: &[NetId], positions: &[usize]) -> Vec<NetId> {
    let mut out: Vec<NetId> = picked.iter().filter(|n| !order.contains(n)).copied().collect();
    out.extend(positions.iter().filter_map(|&p| order.get(p).copied()));
    out
}

/// The PCB panel: filter row, search, and the table of nets. Clicking a row highlights the net and zooms to it;
/// Ctrl/Cmd+click adds or removes a net from the picks, Shift+click picks the rows up to the last pick.
pub fn nets_ui(ui: &mut Ui, pcb: &Pcb, st: &mut PcbState) {
    st.nets.refresh(pcb, st.edit_gen);
    // The board's primary net leads the picks: a net highlighted elsewhere (Ctrl+click on the board, the MCP tool)
    // replaces them, and no highlight clears them.
    match st.highlight_net {
        Some(h) if !st.nets.picked.contains(&h) => st.nets.picked = vec![h],
        None => st.nets.picked.clear(),
        _ => {}
    }
    ui.horizontal(|ui| {
        crate::ui_kit::combo(ui, "nets_filter", filter_label(&st.nets.filter), crate::ui_kit::ComboW::Medium, |ui| {
            ui.selectable_value(&mut st.nets.filter, NetsFilter::All, "All");
            ui.selectable_value(&mut st.nets.filter, NetsFilter::Diff, "Differential pairs");
            for c in &pcb.net_classes {
                ui.selectable_value(&mut st.nets.filter, NetsFilter::Class(c.name.clone()), format!("Class: {}", c.name));
            }
        });
        ui_kit::search_field(ui, &mut st.nets.find, "Search nets");
    });
    ui.add_space(4.0);
    let order = st.nets.visible();
    let total = st.nets.rows.len();
    ui.weak(format!("{} of {total} nets", order.len()));
    // Fill the panel, but never less than MIN_ROWS rows and the header.
    let header = TABLE_ROW_H + 6.0;
    let height = (ui.available_height() - 4.0).max(MIN_ROWS * TABLE_ROW_H + header);
    let order_nets: Vec<NetId> = order.iter().map(|&i| st.nets.rows[i].net).collect();
    let mut picks = picked_positions(&st.nets.picked, &order_nets);
    // The picks are `picks` (multi-select): the table's own single selection is not used.
    let mut sel: Option<usize> = None;
    let mut clicked_col: Option<usize> = None;
    // The column arrangement is kept in the preferences (seen through the UI memory, see `queue_column_set`).
    let ctx = ui.ctx().clone();
    let defs = column_defs();
    let before = seeded_column_set(&ctx, "pcb_nets_table");
    let mut cs = before.clone();
    let ids = cs.visible_ids(&defs);
    let sort_at = ids.iter().position(|i| field_of(i) == st.nets.sort.0).map(|p| (p, st.nets.sort.1));
    let rows = &st.nets.rows;
    let table = Table::new("pcb_nets_table", &[])
        .columns(&mut cs, &defs)
        .height(height)
        .multi_select(&mut picks);
    let table = match sort_at {
        Some(p) => table.sortable(p, &mut clicked_col),
        None => table.header_clicks(&mut clicked_col),
    };
    let changed = table.show(
        ui,
        order.len(),
        &mut sel,
        &mut |ui, pos, col, rect: Rect, _selected| {
            let r = &rows[order[pos]];
            let length_shown = !matches!(r.status, NetStatus::Unrouted) && r.length.total_mm > 0.0;
            match field_of(&ids[col]) {
                0 => cell_text(ui, rect, &r.name, pal::TEXT),
                1 => cell_text(ui, rect, &r.class, pal::TEXT),
                2 => {
                    let text = r.pair.as_ref().map_or(String::new(), |(n, p)| format!("{n} ({})", if *p { "P" } else { "N" }));
                    cell_text(ui, rect, &text, pal::TEXT);
                }
                3 => cell_text(ui, rect, &status_text(r.status), status_colour(r.status)),
                4 => {
                    let text = if length_shown { format!("{:.3}", r.length.total_mm) } else { "-".into() };
                    cell_text(ui, rect, &text, if length_shown { pal::TEXT } else { pal::WEAK });
                }
                5 => cell_text(ui, rect, &format!("{:.3}", r.width.mm()), pal::TEXT),
                _ => cell_text(ui, rect, &format!("{:.2}", r.current_a), pal::TEXT),
            }
        },
        &mut |_, _| {},
    );
    if let Some(f) = clicked_col.and_then(|c| ids.get(c)).map(|id| field_of(id)) {
        st.nets.sort = if st.nets.sort.0 == f { (f, !st.nets.sort.1) } else { (f, false) };
    }
    let dirty = cs != before;
    if dirty {
        queue_column_set(&ctx, "pcb_nets_table", cs);
    }
    columns_release(ui, Id::new("pcb_nets_cols_dirty"), dirty);
    if changed {
        st.nets.picked = picked_after(&st.nets.picked, &order_nets, &picks);
        st.highlight_net = st.nets.picked.last().copied();
        // The nets own the Properties panel while they are picked: the board's object selection gives way.
        st.sel = PcbSel::None;
        st.multi.clear();
        st.focus_rect = st.nets.picked.iter().filter_map(|&n| highlight::net_bbox(pcb, n)).reduce(|a, b| a.union(b));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::length::NetLength;
    use crate::ui_kit::table::pick_rows;
    use crate::units::Nm;

    fn row(name: &str, class: &str, pair: Option<(&str, bool)>, status: NetStatus, len: f64, w: f64, i: f32) -> NetRow {
        NetRow {
            net: NetId(0),
            name: name.into(),
            class: class.into(),
            pair: pair.map(|(n, p)| (n.to_string(), p)),
            status,
            length: NetLength {
                tracks_mm: len,
                via_mm: 0.0,
                total_mm: len,
            },
            width: Nm::from_mm(w),
            current_a: i,
        }
    }

    fn view(rows: Vec<NetRow>) -> NetsView {
        let mut v = NetsView::default();
        v.rows = rows;
        v.gen = Some(0);
        v
    }

    #[test]
    fn filters_by_kind_class_and_search() {
        let mut v = view(vec![
            row("CLK_P", "Default", Some(("CLK", true)), NetStatus::Routed, 10.0, 0.2, 1.0),
            row("GND", "Power", None, NetStatus::Routed, 5.0, 0.5, 2.0),
            row("LED", "Default", None, NetStatus::Unrouted, 0.0, 0.25, 0.9),
        ]);
        assert_eq!(v.visible().len(), 3);
        v.filter = NetsFilter::Diff;
        assert_eq!(v.visible(), vec![0]);
        v.filter = NetsFilter::Class("Power".into());
        assert_eq!(v.visible(), vec![1]);
        v.filter = NetsFilter::All;
        v.find = "clk".into();
        assert_eq!(v.visible(), vec![0]);
        v.find = "power".into();
        assert_eq!(v.visible(), vec![1]);
    }

    #[test]
    fn sorts_by_column_and_puts_unrouted_lengths_last() {
        let mut v = view(vec![
            row("B", "Default", None, NetStatus::Routed, 10.0, 0.2, 1.0),
            row("A", "Default", None, NetStatus::Unrouted, 0.0, 0.25, 0.5),
            row("C", "Default", None, NetStatus::Routed, 2.0, 0.3, 2.0),
        ]);
        assert_eq!(v.visible(), vec![1, 0, 2]); // by name A, B, C
        v.sort = (4, false);
        assert_eq!(v.visible(), vec![1, 2, 0]); // length: unrouted "-" first, then 2 mm, 10 mm
        v.sort = (6, true);
        assert_eq!(v.visible(), vec![2, 0, 1]); // current, descending
        v.sort = (5, false);
        assert_eq!(v.visible(), vec![0, 1, 2]); // width 0.2, 0.25, 0.3
    }

    #[test]
    fn the_chooser_columns_map_to_their_fields() {
        let defs = column_defs();
        let mut fields: Vec<usize> = defs.iter().map(|d| field_of(&d.id)).collect();
        fields.sort_unstable();
        assert_eq!(fields, (0..7).collect::<Vec<_>>(), "every field has one column");
        assert_eq!(defs.last().map(|d| d.id.as_str()), Some("pair"), "Pair is the last (flexible) column");
        assert!(defs.iter().any(|d| d.id == "current" && d.title == "I max"));
        // the default arrangement shows every column
        let mut cs = crate::ui_kit::table::ColumnSet::default();
        assert_eq!(cs.visible_ids(&defs).len(), 7);
    }

    #[test]
    fn status_text_matches_the_states() {
        assert_eq!(status_text(NetStatus::Routed), "Routed");
        assert_eq!(status_text(NetStatus::Partial { done: 1, total: 3 }), "Partial 1/3");
        assert_eq!(status_text(NetStatus::Unrouted), "Unrouted");
        assert_eq!(status_text(NetStatus::NoConnections), "-");
    }

    #[test]
    fn shift_click_picks_the_range_and_ctrl_click_toggles() {
        let order: Vec<NetId> = (1..=6).map(NetId).collect();
        // Plain click on row 1, then Shift+click on row 4: rows 1..=4 are picked, the anchor being row 1.
        let mut pos = picked_positions(&[], &order);
        pick_rows(&mut pos, 1, false, false);
        pick_rows(&mut pos, 4, false, true);
        let picked = picked_after(&[], &order, &pos);
        assert_eq!(picked, vec![NetId(2), NetId(3), NetId(4), NetId(5)]);
        // Ctrl+click on row 3 (net 3) removes it; the primary (last pick) is still net 5.
        let mut pos = picked_positions(&picked, &order);
        pick_rows(&mut pos, 2, true, false);
        let picked = picked_after(&picked, &order, &pos);
        assert_eq!(picked, vec![NetId(2), NetId(4), NetId(5)]);
    }

    #[test]
    fn picks_hidden_by_the_filter_are_kept() {
        let order = vec![NetId(1), NetId(3)];
        // NetId(2) is picked but the search hides it: it has no position and survives the table's report.
        let picked = vec![NetId(2), NetId(1)];
        assert_eq!(picked_positions(&picked, &order), vec![0]);
        assert_eq!(picked_after(&picked, &order, &[1]), vec![NetId(2), NetId(3)]);
    }

    #[test]
    fn refresh_recomputes_only_when_the_generation_moves() {
        let pcb = Pcb::default();
        let mut v = NetsView::default();
        v.refresh(&pcb, 1);
        assert!(v.rows.is_empty());
        // A row planted in the cache survives a refresh with the same generation.
        v.rows.push(row("X", "Default", None, NetStatus::Routed, 1.0, 0.2, 1.0));
        v.refresh(&pcb, 1);
        assert_eq!(v.rows.len(), 1);
        v.refresh(&pcb, 2);
        assert!(v.rows.is_empty());
    }
}
