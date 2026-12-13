//! "Components" section of the PCB panel: a table of the components placed on the board (designator, comment,
//! footprint, library component, layer, lock; optional position, rotation, description and every parameter of
//! their library components). A row click selects the component on the board (Ctrl/Cmd toggles, Shift takes a
//! range); the board selection is shown back in the rows. Right click gives the row menu; the lock is done by the
//! app (`Action::SetFootprintsLocked`), the view changes here.
//!
//! The rows are computed once per board edit (`CompsView::refresh`, keyed by `PcbState::edit_gen`).

use super::{origin, selection, PcbSel, PcbState};
use crate::library::Library;
use crate::model::Pcb;
use crate::ui_kit::table::{cell_text, columns_release, table_state, ColumnDef, ColumnSet, Table, TABLE_ROW_H};
use crate::ui_kit::{self, pal};
use eframe::egui::{self, Color32, Ui};
use std::collections::HashMap;

/// Id of the table in the saved column state (`Prefs::table_columns`).
pub const TABLE_ID: &str = "pcb_components";

/// Rows the table shows at least, however few components there are.
const MIN_ROWS: f32 = 4.0;

/// One component of the board, as the table shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct CompRow {
    /// Index of the footprint in `Pcb::footprints` (the board selection uses it).
    pub index: usize,
    pub designator: String,
    pub comment: String,
    pub footprint: String,
    pub component: String,
    pub layer: &'static str,
    pub locked: bool,
    /// Position relative to the display origin, mm, y up.
    pub x: f64,
    pub y: f64,
    pub rot: f32,
    pub description: String,
    /// Parameters of the library component the footprint was placed from.
    pub params: Vec<(String, String)>,
}

/// The rows of every footprint of the board, in board order. The description and parameters come from the
/// library component the footprint names (its footprint definition gives the description when that is empty).
pub fn collect_rows(pcb: &Pcb, lib: &Library) -> Vec<CompRow> {
    pcb.footprints
        .iter()
        .enumerate()
        .map(|(index, f)| {
            let lc = lib.component(&f.component);
            let description = lc
                .map(|c| c.description.clone())
                .filter(|d| !d.is_empty())
                .or_else(|| pcb.fp_defs.get(&f.footprint).map(|d| d.description.clone()))
                .unwrap_or_default();
            let (x, y) = origin::to_user(pcb, f.pos);
            CompRow {
                index,
                designator: f.designator.clone(),
                comment: f.comment.clone(),
                footprint: f.footprint.clone(),
                component: f.component.clone(),
                layer: if f.bottom { "Bottom" } else { "Top" },
                locked: f.locked,
                x,
                y,
                rot: f.rot_deg,
                description,
                params: lc.map(|c| c.params.clone()).unwrap_or_default(),
            }
        })
        .collect()
}

/// The parameter names of the rows, sorted (ignoring case) and without repeats: one choosable column each.
pub fn param_names(rows: &[CompRow]) -> Vec<String> {
    let mut names: Vec<String> = rows.iter().flat_map(|r| r.params.iter().map(|(k, _)| k.clone())).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

/// The columns the table can show: the fixed ones, then one per parameter (`param:<name>`, hidden at first).
pub fn column_defs(params: &[String]) -> Vec<ColumnDef> {
    let mut out = vec![
        ColumnDef::new("designator", "Designator", true, 100.0),
        ColumnDef::new("comment", "Comment", true, 110.0),
        ColumnDef::new("footprint", "Footprint", true, 130.0),
        ColumnDef::new("component", "Component", true, 120.0),
        ColumnDef::new("layer", "Layer", true, 70.0),
        ColumnDef::new("locked", "Locked", true, 64.0),
        ColumnDef::new("x", "X", false, 80.0),
        ColumnDef::new("y", "Y", false, 80.0),
        ColumnDef::new("rotation", "Rotation", false, 76.0),
        ColumnDef::new("description", "Description", false, 180.0),
    ];
    out.extend(params.iter().map(|p| ColumnDef::new(format!("param:{p}"), p.clone(), false, 110.0)));
    out
}

/// Text of the cell of column `col` for row `r` ("" for a parameter the component does not have).
pub fn cell(r: &CompRow, col: &str) -> String {
    match col {
        "designator" => r.designator.clone(),
        "comment" => r.comment.clone(),
        "footprint" => r.footprint.clone(),
        "component" => r.component.clone(),
        "layer" => r.layer.to_string(),
        "locked" => if r.locked { "Yes" } else { "No" }.to_string(),
        "x" => format!("{:.3}", r.x),
        "y" => format!("{:.3}", r.y),
        "rotation" => format!("{:.1}", r.rot),
        "description" => r.description.clone(),
        other => other
            .strip_prefix("param:")
            .and_then(|p| r.params.iter().find(|(k, _)| k == p))
            .map(|(_, v)| v.clone())
            .unwrap_or_default(),
    }
}

/// The positions (into `rows`) of the rows the table lists, in the order it shows them: those matching the
/// search text (designator, comment, footprint, component, description or a parameter value), sorted by the
/// column `sort` (id, descending) when there is one, else in board order.
pub fn view_order(rows: &[CompRow], query: &str, sort: Option<&(String, bool)>) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<usize> = (0..rows.len())
        .filter(|&i| {
            let r = &rows[i];
            q.is_empty()
                || [&r.designator, &r.comment, &r.footprint, &r.component, &r.description]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&q))
                || r.params.iter().any(|(_, v)| v.to_lowercase().contains(&q))
        })
        .collect();
    if let Some((col, desc)) = sort {
        let numeric = matches!(col.as_str(), "x" | "y" | "rotation");
        out.sort_by(|&a, &b| {
            let (x, y) = (&rows[a], &rows[b]);
            let ord = if numeric {
                let f = |r: &CompRow| match col.as_str() {
                    "x" => r.x,
                    "y" => r.y,
                    _ => r.rot as f64,
                };
                f(x).total_cmp(&f(y))
            } else {
                cell(x, col).to_lowercase().cmp(&cell(y, col).to_lowercase())
            };
            let ord = if *desc { ord.reverse() } else { ord };
            ord.then_with(|| x.designator.cmp(&y.designator)).then_with(|| a.cmp(&b))
        });
    }
    out
}

/// The rows of the table that the board selection holds: `picked` (positions into `order`) for the footprints
/// `board` lists (footprint indices).
pub fn picked_positions(rows: &[CompRow], order: &[usize], board: &[usize]) -> Vec<usize> {
    order
        .iter()
        .enumerate()
        .filter(|(_, &r)| board.contains(&rows[r].index))
        .map(|(p, _)| p)
        .collect()
}

/// The footprint indices of the table positions `picked` (see `picked_positions`).
pub fn footprints_of(rows: &[CompRow], order: &[usize], picked: &[usize]) -> Vec<usize> {
    picked.iter().filter_map(|&p| order.get(p)).map(|&r| rows[r].index).collect()
}

/// State of the Components section: the search text, the sort, the zoom toggle and the cached rows.
#[derive(Default)]
pub struct CompsView {
    pub find: String,
    /// Sort column id and descending flag; None = board order.
    pub sort: Option<(String, bool)>,
    /// Zoom the board to the selection when a row selects a component.
    pub zoom_on_select: bool,
    gen: Option<u64>,
    rows: Vec<CompRow>,
    params: Vec<String>,
}

impl CompsView {
    /// Recomputes the rows when the board changed since the last call (`gen` = `PcbState::edit_gen`).
    pub fn refresh(&mut self, pcb: &Pcb, lib: &Library, gen: u64) {
        if self.gen != Some(gen) {
            self.rows = collect_rows(pcb, lib);
            self.params = param_names(&self.rows);
            self.gen = Some(gen);
        }
    }
}

/// What the Components section asks of the app: a lock change for these footprints (`true` = lock).
#[derive(Default)]
pub struct PanelOut {
    pub lock: Option<(Vec<usize>, bool)>,
    /// Designators to replace with another library component (Replace Component window).
    pub replace: Option<Vec<String>>,
}

/// The Components section: the search field, the zoom toggle, the count and the table. Returns the requests
/// for the app. `cols` is the saved column state of every table (`Prefs::table_columns`).
pub fn components_ui(ui: &mut Ui, pcb: &Pcb, st: &mut PcbState, lib: &Library, cols: &mut HashMap<String, ColumnSet>) -> PanelOut {
    let mut out = PanelOut::default();
    st.comps.refresh(pcb, lib, st.edit_gen);
    let defs = column_defs(&st.comps.params);
    ui.horizontal(|ui| {
        ui_kit::search_field(ui, &mut st.comps.find, "Filter components");
        if ui_kit::chip(ui, "Zoom on select", st.comps.zoom_on_select).clicked() {
            st.comps.zoom_on_select = !st.comps.zoom_on_select;
        }
    });
    let order = view_order(&st.comps.rows, &st.comps.find, st.comps.sort.as_ref());
    ui.weak(format!("{} of {} components", order.len(), st.comps.rows.len()));
    if st.comps.rows.is_empty() {
        ui.weak("No components on this board.");
        return out;
    }
    let before = table_state(cols, TABLE_ID).clone();
    let mut state = std::mem::take(table_state(cols, TABLE_ID));
    let ids = state.visible_ids(&defs);
    let rows = &st.comps.rows;
    let board: Vec<usize> = selection::selected(st)
        .iter()
        .filter_map(|s| if let PcbSel::Fp(i) = s { Some(*i) } else { None })
        .collect();
    let mut picked = picked_positions(rows, &order, &board);
    let picked_before = footprints_of(rows, &order, &picked);
    let mut want_zoom: Option<Vec<usize>> = None;
    let mut want_select: Option<Vec<usize>> = None;
    let mut lock: Option<(Vec<usize>, bool)> = None;
    let mut replace: Option<Vec<String>> = None;
    let sort_pos = st.comps.sort.as_ref().and_then(|(c, _)| ids.iter().position(|i| i == c));
    let fit = |row: usize, col: &str| cell(&rows[order[row]], col);
    let height = (ui.available_height() - 4.0).max(MIN_ROWS * TABLE_ROW_H + TABLE_ROW_H + 6.0);
    let mut clicked_col: Option<usize> = None;
    let mut table = Table::new(TABLE_ID, &[]).height(height).columns(&mut state, &defs).fit_text(&fit);
    table = match sort_pos {
        Some(p) => table.sortable((p, st.comps.sort.as_ref().is_some_and(|s| s.1)), &mut clicked_col),
        None => table.header_clicks(&mut clicked_col),
    };
    let mut sel = None;
    let _ = table.multi_select(&mut picked).show(
        ui,
        order.len(),
        &mut sel,
        &mut |ui, n, k, rect, selected| {
            let r = &rows[order[n]];
            let text = cell(r, &ids[k]);
            let color = if selected {
                Color32::WHITE
            } else if r.locked && ids[k] == "locked" {
                pal::WEAK
            } else {
                pal::TEXT
            };
            cell_text(ui, rect, &text, color);
        },
        &mut |n, resp| {
            let r = &rows[order[n]];
            if resp.double_clicked() {
                want_zoom = Some(vec![r.index]);
            }
            resp.context_menu(|ui| {
                ui.set_min_width(200.0);
                // The targets: the picked rows when this one is among them, else this row alone.
                let targets = if picked_before.contains(&r.index) {
                    picked_before.clone()
                } else {
                    vec![r.index]
                };
                let locked = targets.iter().filter(|&&i| rows.iter().any(|x| x.index == i && x.locked)).count();
                let unlocked = targets.iter().filter(|&&i| rows.iter().any(|x| x.index == i && !x.locked)).count();
                let label = if targets.len() > 1 {
                    format!("{} components", targets.len())
                } else {
                    r.designator.clone()
                };
                ui.weak(label);
                ui.separator();
                if ui_kit::menu_row(ui, None, None, "Replace Component...", "", true) {
                    replace = Some(rows.iter().filter(|x| targets.contains(&x.index)).map(|x| x.designator.clone()).collect());
                    ui.close_menu();
                }
                if ui_kit::menu_row(ui, None, None, "Select on board", "", true) {
                    want_select = Some(targets.clone());
                    ui.close_menu();
                }
                if ui_kit::menu_row(ui, None, None, "Zoom to selection", "", true) {
                    want_zoom = Some(targets.clone());
                    ui.close_menu();
                }
                ui.separator();
                if ui_kit::menu_row(ui, None, None, "Lock", "", unlocked > 0) {
                    lock = Some((targets.clone(), true));
                    ui.close_menu();
                }
                if ui_kit::menu_row(ui, None, None, "Unlock", "", locked > 0) {
                    lock = Some((targets.clone(), false));
                    ui.close_menu();
                }
            });
        },
    );
    if let Some(c) = clicked_col {
        if let Some(id) = ids.get(c) {
            st.comps.sort = match &st.comps.sort {
                Some((cur, desc)) if cur == id => Some((id.clone(), !desc)),
                _ => Some((id.clone(), false)),
            };
        }
    }
    let changed = picked_footprints_changed(&picked_before, &footprints_of(&st.comps.rows, &order, &picked));
    let now_fp = footprints_of(&st.comps.rows, &order, &picked);
    if changed {
        let list: Vec<PcbSel> = now_fp.iter().map(|&i| PcbSel::Fp(i)).collect();
        let list = super::props_board::keep_on(&super::obj_kind::pick_mask(&st.sel_filter, &st.obj_vis), list);
        selection::select_list(st, list.clone());
        if st.comps.zoom_on_select {
            st.focus_rect = selection::selection_bbox(pcb, &list);
        }
    }
    if let Some(list) = want_select {
        let list: Vec<PcbSel> = list.iter().map(|&i| PcbSel::Fp(i)).collect();
        selection::select_list(st, super::props_board::keep_on(&super::obj_kind::pick_mask(&st.sel_filter, &st.obj_vis), list));
    }
    if let Some(list) = want_zoom {
        let list: Vec<PcbSel> = list.iter().map(|&i| PcbSel::Fp(i)).collect();
        st.focus_rect = selection::selection_bbox(pcb, &list);
    }
    out.lock = lock;
    out.replace = replace;
    let changed_cols = state != before;
    cols.insert(TABLE_ID.to_string(), state);
    columns_release(ui, egui::Id::new("pcb_components_cols_dirty"), changed_cols);
    out
}

/// True when the footprints picked in the table differ from the ones before the frame.
fn picked_footprints_changed(before: &[usize], now: &[usize]) -> bool {
    let mut a = before.to_vec();
    let mut b = now.to_vec();
    a.sort_unstable();
    b.sort_unstable();
    a != b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::LibComponent;
    use crate::model::{Footprint, FootprintDef};
    use crate::ui_kit::table::pick_rows;
    use crate::units::Nm;

    fn fp(designator: &str, footprint: &str, component: &str, pos: (f32, f32), locked: bool) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: footprint.into(),
            designator: designator.into(),
            comment: "10k".into(),
            pos: [Nm::from_mm_f32(pos.0), Nm::from_mm_f32(pos.1)],
            rot_deg: 90.0,
            bottom: false,
            component: component.into(),
            locked,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    fn board() -> (Pcb, Library) {
        let mut pcb = Pcb::default();
        pcb.footprints = vec![
            fp("R2", "R0603", "RES", (5.0, 1.0), false),
            fp("C1", "C0805", "CAP", (1.0, 2.0), true),
            fp("R10", "R0603", "RES", (3.0, 9.0), false),
        ];
        pcb.footprints[2].bottom = true;
        pcb.fp_defs.insert(
            "C0805".into(),
            FootprintDef {
                name: "C0805".into(),
                description: "Capacitor 0805".into(),
                ..FootprintDef::default()
            },
        );
        let mut res = LibComponent::blank();
        res.name = "RES".into();
        res.description = "Resistor".into();
        res.params = vec![("Tolerance".into(), "1%".into())];
        let mut cap = LibComponent::blank();
        cap.name = "CAP".into();
        cap.params = vec![("Voltage".into(), "50V".into()), ("Tolerance".into(), "10%".into())];
        let lib = Library::in_memory(vec![res, cap], vec![], vec![], vec![]);
        (pcb, lib)
    }

    #[test]
    fn rows_come_from_the_board_and_the_library() {
        let (pcb, lib) = board();
        let rows = collect_rows(&pcb, &lib);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].designator, "R2");
        assert_eq!(rows[0].layer, "Top");
        assert_eq!(rows[2].layer, "Bottom");
        assert_eq!(rows[1].description, "Capacitor 0805", "from the footprint when the component has none");
        assert_eq!(rows[0].description, "Resistor");
        assert_eq!(rows[0].params, vec![("Tolerance".to_string(), "1%".to_string())]);
        assert!(rows[1].locked && !rows[0].locked);
        // x and y are shown from the display origin, y up: R2 (5, 1) sits right of C1 (1, 2), and lower on
        // the board (smaller board y) than R10 (3, 9), so its y up value is the larger one
        assert!(rows[0].x > rows[1].x && rows[0].y > rows[2].y);
    }

    #[test]
    fn parameter_columns_are_collected_from_the_components_shown() {
        let (pcb, lib) = board();
        let rows = collect_rows(&pcb, &lib);
        assert_eq!(param_names(&rows), vec!["Tolerance", "Voltage"], "sorted, once each");
        let defs = column_defs(&param_names(&rows));
        let p = defs.iter().find(|d| d.id == "param:Voltage").expect("a column for Voltage");
        assert!(!p.shown && p.title == "Voltage");
        assert_eq!(cell(&rows[1], "param:Voltage"), "50V");
        assert_eq!(cell(&rows[0], "param:Voltage"), "", "a missing parameter is empty");
    }

    #[test]
    fn filter_matches_designator_footprint_and_parameter_values() {
        let (pcb, lib) = board();
        let rows = collect_rows(&pcb, &lib);
        assert_eq!(view_order(&rows, "", None), vec![0, 1, 2]);
        assert_eq!(view_order(&rows, "  r1 ", None), vec![2], "R10 matches, case-insensitive");
        assert_eq!(view_order(&rows, "0805", None), vec![1]);
        assert_eq!(view_order(&rows, "50v", None), vec![1], "a parameter value is searched");
        assert!(view_order(&rows, "nothing like this", None).is_empty());
    }

    #[test]
    fn sort_by_a_column_both_ways_and_by_number() {
        let (pcb, lib) = board();
        let rows = collect_rows(&pcb, &lib);
        let asc = ("designator".to_string(), false);
        assert_eq!(view_order(&rows, "", Some(&asc)), vec![1, 2, 0], "C1, R10, R2 (by designator text)");
        let desc = ("designator".to_string(), true);
        assert_eq!(view_order(&rows, "", Some(&desc)), vec![0, 2, 1]);
        // y is up: the highest board y (R10, 9) has the smallest value, so it comes first
        let by_y = ("y".to_string(), false);
        assert_eq!(view_order(&rows, "", Some(&by_y)), vec![2, 1, 0], "R10, C1, R2");
        let by_x = ("x".to_string(), true);
        assert_eq!(view_order(&rows, "", Some(&by_x)), vec![0, 2, 1], "x 5, 3, 1");
    }

    #[test]
    fn the_table_and_the_board_selection_agree() {
        let (pcb, lib) = board();
        let rows = collect_rows(&pcb, &lib);
        let order = view_order(&rows, "", None);
        // the board selects C1 (footprint 1): its row is picked
        assert_eq!(picked_positions(&rows, &order, &[1]), vec![1]);
        // footprints of picked rows, in table order
        let picked = vec![0, 2];
        assert_eq!(footprints_of(&rows, &order, &picked), vec![0, 2]);
        // a filter hides rows: the picked positions only count the rows shown
        let shown = view_order(&rows, "r10", None);
        assert_eq!(shown, vec![2]);
        assert_eq!(picked_positions(&rows, &shown, &[1]), Vec::<usize>::new());
        assert!(!picked_footprints_changed(&[0, 2], &[2, 0]), "the same set in another order is not a change");
        assert!(picked_footprints_changed(&[0], &[0, 1]));
    }

    #[test]
    fn row_clicks_pick_one_toggle_or_take_a_range() {
        let mut list = vec![];
        pick_rows(&mut list, 2, false, false);
        assert_eq!(list, vec![2], "a click picks one row");
        pick_rows(&mut list, 0, true, false);
        assert_eq!(list, vec![2, 0], "Ctrl adds");
        pick_rows(&mut list, 2, true, false);
        assert_eq!(list, vec![0], "Ctrl on a picked row removes it");
        pick_rows(&mut list, 4, false, true);
        assert_eq!(list, vec![0, 1, 2, 3, 4], "Shift takes the range from the last picked row");
    }
}
