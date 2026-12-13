//! Properties panel content for a schematic sheet.
pub use crate::sheet_geom::obj_kind::FILTERS;

use super::{Sel, SheetState};
use crate::model::*;
use eframe::egui::Ui;

/// Properties panel content for a sheet. Returns true when the sheet changed.
pub fn properties_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, units_mm: &mut bool) -> bool {
    let before = sheet.clone();
    let mut changed = false;
    let mm = *units_mm;

    if let Some(hits) = crate::app::similar_section::take_sheet_pick(ui.ctx()) {
        let hits = super::selection::keep_shown(sheet, &super::obj_kind::pick_mask(&st.filter, &st.vis), hits);
        st.sel = hits.first().copied().unwrap_or(Sel::None);
        st.multi = hits;
    }
    if st.multi.len() >= 2 {
        changed |= if super::props_part::all_parts(sheet, st) {
            super::props_part::multi_ui(ui, sheet, st, mm)
        } else if let Some(c) = super::props_conn::multi_ui(ui, sheet, st, mm) {
            c
        } else {
            super::props_multi::form(ui, sheet, st, mm)
        };
    } else {
        match st.sel {
            Sel::Part(i) if i < sheet.parts.len() => {
                changed |= super::props_part::part_ui(ui, sheet, st, i, mm);
                crate::app::similar_section::sheet_section(ui, sheet, Sel::Part(i));
            }
            Sel::Label(i) if i < sheet.labels.len() => {
                changed |= super::props_wire::label_ui(ui, sheet, st, i, mm);
                crate::app::similar_section::sheet_section(ui, sheet, Sel::Label(i));
            }
            Sel::Wire(i) if i < sheet.wires.len() => {
                changed |= super::props_wire::wire_ui(ui, sheet, st, i, mm);
            }
            Sel::Junction(_)
            | Sel::NoErc(_)
            | Sel::ParamSet(_)
            | Sel::DiffPairMark(_)
            | Sel::Port(_)
            | Sel::OffSheet(_)
            | Sel::Bus(_)
            | Sel::BusEntry(_)
            | Sel::SheetSymbol(_)
            | Sel::SheetEntry(..)
            | Sel::Text(_)
            | Sel::Note(_)
            | Sel::Drawing(_)
            | Sel::PartText(..) => {
                changed |= super::obj_props::ui(ui, sheet, st, mm);
            }
            _ => {
                changed |= super::props_doc::document_options(ui, sheet, st, units_mm);
            }
        }
    }

    if changed {
        if !st.prop_editing {
            st.undo.push(before);
            st.redo.clear();
            st.prop_editing = true;
        }
    } else if !ui.ctx().wants_keyboard_input() && ui.ctx().dragged_id().is_none() {
        st.prop_editing = false;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_text(shapes: &[eframe::egui::epaint::Shape], out: &mut Vec<String>) {
        use eframe::egui::epaint::Shape;
        for s in shapes {
            match s {
                Shape::Text(t) => out.push(t.galley.text().to_string()),
                Shape::Vec(v) => all_text(v, out),
                _ => {}
            }
        }
    }

    #[test]
    fn the_sheet_properties_have_no_search_field_and_no_tabs() {
        use eframe::egui::{CentralPanel, Context, RawInput};
        let ctx = Context::default();
        // The app's fonts (the bold family) take effect from the next pass: one empty pass first.
        crate::ui_kit::setup_fonts(&ctx);
        let _ = ctx.run(RawInput::default(), |_| {});
        let mut sheet = Sheet::default();
        let mut st = SheetState::new();
        let mut mm = true;
        let out = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                properties_ui(ui, &mut sheet, &mut st, &mut mm);
            });
        });
        let mut texts = vec![];
        for c in &out.shapes {
            all_text(std::slice::from_ref(&c.shape), &mut texts);
        }
        for want in ["Document Options", "Selection Filter", "General", "Page Options"] {
            assert!(texts.iter().any(|t| t == want), "missing {want}: {texts:?}");
        }
        assert!(texts.iter().all(|t| !t.contains("Search")), "no search field: {texts:?}");
        // The parameters' own filter ("Parameters" among the selection chips) stays; the tab's "Rules" choice does not.
        assert!(texts.iter().all(|t| t != "Rules"), "the parameters are in their own pane: {texts:?}");
    }

    #[test]
    fn a_sheet_without_a_template_has_the_block_and_frame_rows_too() {
        use eframe::egui::{CentralPanel, Context, RawInput};
        let ctx = Context::default();
        crate::ui_kit::setup_fonts(&ctx);
        let _ = ctx.run(RawInput::default(), |_| {});
        let mut sheet = Sheet::default();
        let mut st = SheetState::new();
        let mut mm = true;
        assert!(st.title_block.is_none(), "no template");
        let out = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                properties_ui(ui, &mut sheet, &mut st, &mut mm);
            });
        });
        let mut texts = vec![];
        for c in &out.shapes {
            all_text(std::slice::from_ref(&c.shape), &mut texts);
        }
        for want in ["Show Zones", "Frame", "Margin", "Grid origin", "Title block corner", "Show title block"] {
            assert!(texts.iter().any(|t| t == want), "the built-in block has the row {want}: {texts:?}");
        }
    }
}
