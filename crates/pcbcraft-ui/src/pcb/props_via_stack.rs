//! The Via Stack section of the via Properties: the cross-section thumbnail
//! of a via through the stack-up, and the Full Stack table (one diameter per copper layer of the span).

use super::props_track::{len_field, MIXED};
use super::props_via::{pad_dia, short_layer, span_layers, span_of, ViaSet};
use crate::model::{Layer, Pcb, Via};
use crate::ui_kit;
use crate::ui_kit::mixed::common;
use crate::ui_kit::table::{cell_ui, ColumnDef, SavedColumns, Table};
use crate::units::Nm;
use eframe::egui::{vec2, Color32, Rect, Ui};

/// Height of the thumbnail (px); its width is the form's width.
const THUMB_H: f32 = 120.0;
/// The via thumbnail: a 3/4 perspective view of the via through a semi-transparent piece of the board
/// (`thumb3d::via`), centred in the panel, the form's width; `col` gives the View Configuration layer colours.
pub fn thumbnail(ui: &mut Ui, pcb: &Pcb, vi: usize, col: &dyn Fn(Layer) -> Color32) {
    let rect = ui_kit::centered_rect(ui, vec2(ui_kit::form_width(), THUMB_H));
    super::thumb3d::via(&ui.painter_at(rect), rect, pcb, vi, col);
}

/// The Full Stack table of the selected vias: one row per copper layer of their common span, with its diameter
/// (a dash where they differ). Edits push `ViaSet::FullDia`. Vias with different spans show a dash instead.
pub fn full_stack_table(ui: &mut Ui, pcb: &Pcb, idx: &[usize], mm: bool, sets: &mut Vec<ViaSet>) {
    let stack = &pcb.stackup;
    let cu = stack.copper_layers();
    let vias: Vec<&Via> = idx.iter().map(|&i| &pcb.vias[i]).collect();
    if !vias.windows(2).all(|w| span_of(w[0], &cu) == span_of(w[1], &cu)) {
        ui_kit::prop_row(ui, "Diameter", |ui| ui.weak(MIXED));
        return;
    }
    let rows: Vec<(Layer, Option<Nm>)> = span_layers(vias[0], &cu)
        .into_iter()
        .map(|l| (l, common(vias.iter().map(|v| pad_dia(stack, v, l)))))
        .collect();
    let defs = [ColumnDef::new("layer", "Layer", true, 120.0), ColumnDef::new("dia", "Diameter", true, 180.0)];
    let mut saved = SavedColumns::load(ui.ctx(), "pcb_props_via_full", &defs);
    let ids = saved.set.visible_ids(&defs);
    let mut none = None;
    crate::ui_kit::in_form(ui, |ui| {
        Table::new("pcb_props_via_full", &[]).not_selectable().columns(&mut saved.set, &defs).show(
            ui,
            rows.len(),
            &mut none,
            &mut |ui: &mut Ui, row: usize, col: usize, rect: Rect, _: bool| {
                let mut c = cell_ui(ui, rect);
                let (layer, d) = rows[row];
                match ids[col].as_str() {
                    "layer" => {
                        c.label(short_layer(layer));
                    }
                    _ => {
                        if let Some(nd) = len_field(&mut c, &format!("via_full_{row}"), d, mm, true, 120.0) {
                            sets.push(ViaSet::FullDia(layer, nd));
                        }
                    }
                }
            },
            &mut |_, _| {},
        )
    });
    saved.end(ui);
}
