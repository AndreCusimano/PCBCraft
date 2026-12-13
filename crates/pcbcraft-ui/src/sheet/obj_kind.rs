//! The editor side of `sheet_geom/obj_kind.rs`: the items that draw or read the editor state. The rest is re-exported.

#[cfg(test)]
use super::Sel;
use super::SheetState;
pub(crate) use crate::sheet_geom::obj_kind::*;
use crate::ui_kit::table;
use crate::ui_kit::{self, pal};
use eframe::egui::{self, Stroke, Ui};

impl SheetState {
    /// Whether the objects of kind `k` are drawn (View Configuration > Object Visibility).
    pub fn kind_shown(&self, k: SheetKind) -> bool {
        self.vis[k.idx()]
    }

    /// The selection filter with the hidden kinds switched off: what the pick functions take.
    pub fn pick_filter(&self) -> [bool; KINDS] {
        pick_mask(&self.filter, &self.vis)
    }

    /// True when every kind is drawn (the drawing then needs no filtered copy of the sheet).
    pub fn all_shown(&self) -> bool {
        self.vis.iter().all(|v| *v)
    }
}

/// The schematic's View Configuration: the Object Visibility table (an eye per kind, All Objects first), in
/// the style of the board's. Returns true when a visibility changed (the view only; the sheet is untouched).
pub fn view_config_ui(ui: &mut Ui, st: &mut SheetState) -> bool {
    let before = st.vis;
    let mut open = ui.data(|d| d.get_temp::<bool>(egui::Id::new("sch_vc_objvis"))).unwrap_or(true);
    ui_kit::section(ui, "Object Visibility", &mut open);
    ui.data_mut(|d| d.insert_temp(egui::Id::new("sch_vc_objvis"), open));
    if open {
        egui::Frame::default()
            .fill(pal::FIELD)
            .stroke(Stroke::new(1.0_f32, pal::BORDER))
            .inner_margin(egui::Margin::same(4))
            .show(ui, |ui| {
                // Row 0 is All Objects and stays on top; the kinds after it sort by a click on Name.
                let defs = [table::ColumnDef::new("name", "Name", true, 220.0)];
                let mut saved = table::SavedColumns::load(ui.ctx(), "sch_objvis", &defs);
                let ids = saved.set.visible_ids(&defs);
                let rows = visibility_rows();
                let view = table::ListOrder::new(ui.ctx(), "sch_objvis", &ids, rows.len(), &["name"], |i, _| {
                    table::SortVal::Text(rows[i].name().to_string())
                });
                let mut clicked: Option<usize> = None;
                let mut sel = None;
                let table = view.apply(
                    table::Table::new("sch_objvis", &[]).not_selectable().columns(&mut saved.set, &defs),
                    &mut clicked,
                );
                table.show(
                    ui,
                    rows.len() + 1,
                    &mut sel,
                    &mut |ui, row, _col, rect, _| {
                        let mut cu = table::cell_ui(ui, rect);
                        if row == 0 {
                            let mut all = st.vis.iter().all(|v| *v);
                            if ui_kit::eye_toggle(&mut cu, &mut all) {
                                st.vis = [all; KINDS];
                            }
                            cu.label("All Objects");
                        } else {
                            let kind = rows[view.data(row - 1)];
                            ui_kit::eye_toggle(&mut cu, &mut st.vis[kind.idx()]);
                            cu.label(kind.name());
                        }
                    },
                    &mut |_, _| {},
                );
                view.finish(ui.ctx(), "sch_objvis", clicked);
                saved.end(ui);
            });
    }
    st.vis != before
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_sheet, Wire};
    use eframe::egui::pos2;

    #[test]
    fn every_filter_chip_has_a_visibility_row_of_the_same_name() {
        assert_eq!(super::super::panels::FILTERS.len(), KINDS);
        let rows = visibility_rows();
        for (k, name) in SheetKind::ALL.iter().zip(super::super::panels::FILTERS) {
            assert_eq!(k.name(), name);
            assert!(rows.contains(k), "{name} has a visibility row");
        }
    }

    #[test]
    fn hiding_wires_drops_them_from_the_drawn_copy_and_from_hits() {
        let mut sheet = demo_sheet();
        sheet.wires = vec![Wire {
            color: None,
            locked: false,
            width: Default::default(),
            points: vec![[100.0, 100.0], [300.0, 100.0]],
            net_no: 0,
        }];
        let mut st = SheetState::new();
        assert_eq!(super::super::geom_hit::hit(&sheet, pos2(200.0, 100.0), 2.0, &st.pick_filter()), Sel::Wire(0));
        st.vis[SheetKind::Wires.idx()] = false;
        assert!(visible_copy(&sheet, &st.vis).wires.is_empty());
        assert_eq!(visible_copy(&sheet, &st.vis).parts.len(), sheet.parts.len());
        assert_eq!(super::super::geom_hit::hit(&sheet, pos2(200.0, 100.0), 2.0, &st.pick_filter()), Sel::None);
        // The filter chip stays on.
        assert!(st.filter[SheetKind::Wires.idx()]);
    }

    #[test]
    fn hiding_components_keeps_power_ports() {
        let sheet = demo_sheet();
        let mut vis = [true; KINDS];
        vis[SheetKind::Components.idx()] = false;
        let copy = visible_copy(&sheet, &vis);
        assert!(copy.parts.iter().all(|p| SheetKind::of_part(&sheet, p) != SheetKind::Components));
    }
}
