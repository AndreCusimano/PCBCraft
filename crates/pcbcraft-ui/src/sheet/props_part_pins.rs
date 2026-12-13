//! The editor side of `sheet_geom/props_part_pins.rs`: the items that draw or read the editor state. The rest is re-exported.

use super::props_part::pin_type_label;
use crate::model::{Part, PinDef};
pub(crate) use crate::sheet_geom::props_part_pins::*;
use crate::ui_kit::pal;
use crate::ui_kit::table::{self as props_table, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
use eframe::egui::{self, Ui};

/// The Pins section of the part: the pins of its symbol unit (`pins`), with `nets[i]` the net of pin `i` ("—"
/// when there is none or the netlist is not at hand). Returns true when a Type or Hidden value changed.
pub fn pins_section(ui: &mut Ui, part: &mut Part, pins: &[PinDef], nets: &[String]) -> bool {
    let mut changed = false;
    let n = pins.len();
    // The columns share the form's width (the table sits in `ui_kit::in_form`, like `props_classes::show_form`).
    let fw = crate::ui_kit::form_width();
    let defs = [
        ColumnDef::new("number", "No.", true, fw * 0.11),
        ColumnDef::new("name", "Name", true, fw * 0.19),
        ColumnDef::new("ptype", "Type", true, fw * 0.30),
        ColumnDef::new("net", "Net", true, fw * 0.20),
        ColumnDef::new("hidden", "Hidden", true, fw * 0.15),
    ];
    let mut saved = SavedColumns::load(ui.ctx(), "part_pins_sec", &defs);
    let ids = saved.set.visible_ids(&defs);
    // The sort reads the overrides as they are now; the rows below edit them.
    let now = part.pin_overrides.clone();
    let view = ListOrder::new(ui.ctx(), "part_pins_sec", &ids, n, &["number", "name", "ptype", "net"], |i, c| {
        SortVal::Text(match c {
            "number" => pins[i].number.clone(),
            "name" => pins[i].name.clone(),
            "net" => nets.get(i).cloned().unwrap_or_default(),
            _ => pin_type_label(pin_io(pins[i].ptype, override_of(&now, &pins[i].number))).to_string(),
        })
    });
    let mut clicked: Option<usize> = None;
    let table = view.apply(Table::new("part_pins_sec", &[]).not_selectable().columns(&mut saved.set, &defs), &mut clicked);
    let ovs = &mut part.pin_overrides;
    table.show(
        ui,
        n,
        &mut None,
        &mut |ui, row, col, rect, _| {
            let k = view.data(row);
            let pin = &pins[k];
            let ov = override_of(ovs, &pin.number).cloned();
            match ids[col].as_str() {
                "number" => props_table::cell_text(ui, rect, &pin.number, pal::TEXT),
                "name" => props_table::cell_text(ui, rect, &pin.name, pal::TEXT),
                "ptype" => {
                    let cur = pin_io(pin.ptype, ov.as_ref());
                    let mut c = props_table::cell_ui(ui, rect);
                    let mut pick = cur;
                    props_table::cell_combo(&mut c, ("part_pin_type", k), pin_type_label(cur), |ui| {
                        for t in TYPES {
                            ui.selectable_value(&mut pick, t, pin_type_label(t));
                        }
                    });
                    if pick != cur && set_io(ovs, &pin.number, pick, pin.ptype) {
                        changed = true;
                    }
                }
                "net" => {
                    let net = nets.get(k).map_or("—", |s| s.as_str());
                    props_table::cell_text(ui, rect, net, if net == "—" { pal::WEAK } else { pal::TEXT });
                }
                _ => {
                    let was = pin_hidden(false, ov.as_ref());
                    let mut hidden = was;
                    let r = egui::Rect::from_min_size(rect.min + egui::vec2(6.0, 2.0), egui::vec2(18.0, 18.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
                        ui.checkbox(&mut hidden, "");
                    });
                    if hidden != was && set_hidden(ovs, &pin.number, hidden, false) {
                        changed = true;
                    }
                }
            }
        },
        &mut |_, _| {},
    );
    view.finish(ui.ctx(), "part_pins_sec", clicked);
    saved.end(ui);
    if n == 0 {
        ui.weak("No pins");
    }
    changed
}
