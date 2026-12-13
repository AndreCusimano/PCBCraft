//! The Grid Manager section of the board Properties (no selection): the table of grid zones (On, Name, Type,
//! Step, Area), the selected zone's details below it, Add (Cartesian / Polar), Delete and Up / Down (priority).
//! The zones themselves (area, snapping, drawing) are in `grid_zones`.

use super::grid_zones;
use super::PcbState;
use crate::model::{GridArea, GridKind, GridZone, Pcb};
use crate::ui_kit;
use crate::ui_kit::table::{cell_text, cell_ui, ColumnDef, SavedColumns, Table};
use crate::units::{pt_from_mm_f32, trim_num, Nm, Pt};
use eframe::egui::{self, Color32, Ui};

/// Rows the zone table shows before it scrolls.
const ZONE_ROWS: usize = 6;
const ZONE_ROW_H: f32 = 24.0;

/// A length edited in mm or mils; true when it changed.
fn len_drag(ui: &mut Ui, mm: bool, v: &mut Nm) -> bool {
    let mut shown = if mm { v.mm() } else { v.mm() / 0.0254 };
    let r = ui.add(
        egui::DragValue::new(&mut shown)
            .speed(if mm { 0.05 } else { 2.0 })
            .suffix(if mm { " mm" } else { " mil" })
            .range(0.001..=f64::MAX),
    );
    if r.changed() {
        *v = Nm::from_mm_f32(if mm { shown } else { shown * 0.0254 });
    }
    r.changed()
}

/// A board point as X and Y (model coordinates, from the top-left corner of the board).
fn point_drag(ui: &mut Ui, mm: bool, p: &mut Pt) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        changed |= len_drag(ui, mm, &mut p[0]);
        changed |= len_drag(ui, mm, &mut p[1]);
    });
    changed
}

/// The step of a zone as the table shows it.
fn step_text(z: &GridZone, mm: bool) -> String {
    match z.kind {
        GridKind::Cartesian if z.step == z.step_y => super::fmt_mm(z.step.mm(), mm),
        GridKind::Cartesian => format!("{} / {}", super::fmt_mm(z.step.mm(), mm), super::fmt_mm(z.step_y.mm(), mm)),
        GridKind::Polar => format!("{} / {}°", super::fmt_mm(z.step.mm(), mm), trim_num(z.angle_deg as f64, 2)),
    }
}

/// The area of a zone as the table shows it.
fn area_text(area: &GridArea) -> String {
    match area {
        GridArea::Board => "Board".into(),
        GridArea::Rect { .. } => "Rect".into(),
        GridArea::Room(n) => format!("Room {n}"),
    }
}

/// Grid Manager: returns true when the board changed.
pub fn ui(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState, mm: bool) -> bool {
    let mut changed = false;
    if st.grid_sel.is_some_and(|i| i >= pcb.grid_zones.len()) {
        st.grid_sel = None;
    }
    let n = pcb.grid_zones.len();

    // Buttons above the table: Add (a menu of the two kinds), Delete, Up and Down (priority).
    let mut add = None;
    let sel = st.grid_sel;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.menu_button("Add ▾", |ui| {
            if ui.button("Cartesian grid").clicked() {
                add = Some(GridKind::Cartesian);
                ui.close_menu();
            }
            if ui.button("Polar grid").clicked() {
                add = Some(GridKind::Polar);
                ui.close_menu();
            }
        });
        if ui_kit::small_bordered_button_enabled(ui, sel.is_some(), "Delete").clicked() {
            if let Some(i) = sel {
                pcb.grid_zones.remove(i);
                st.grid_sel = None;
                st.grid_pick = None;
                changed = true;
            }
        }
        if ui_kit::small_bordered_button_enabled(ui, sel.is_some_and(|i| i > 0), "Up")
            .on_hover_text("Higher priority")
            .clicked()
        {
            if let Some(i) = sel {
                pcb.grid_zones.swap(i, i - 1);
                st.grid_sel = Some(i - 1);
                changed = true;
            }
        }
        if ui_kit::small_bordered_button_enabled(ui, sel.is_some_and(|i| i + 1 < n), "Down")
            .on_hover_text("Lower priority")
            .clicked()
        {
            if let Some(i) = sel {
                pcb.grid_zones.swap(i, i + 1);
                st.grid_sel = Some(i + 1);
                changed = true;
            }
        }
    });
    if let Some(kind) = add {
        let name = format!("Grid {}", pcb.grid_zones.len() + 1);
        pcb.grid_zones.push(GridZone::new(&name, kind));
        st.grid_sel = Some(pcb.grid_zones.len() - 1);
        changed = true;
    }
    ui.add_space(4.0);

    // The compact table; the first row has the highest priority. The row order is the priority, so the table
    // is not sorted (only the column chooser).
    let defs = [
        ColumnDef::new("on", "On", true, 40.0).locked(),
        ColumnDef::new("name", "Name", true, 80.0),
        ColumnDef::new("type", "Type", true, 70.0),
        ColumnDef::new("step", "Step", true, 110.0),
        ColumnDef::new("area", "Area", true, 90.0),
    ];
    let mut saved = SavedColumns::load(ui.ctx(), "pcb_grid_zones", &defs);
    let ids = saved.set.visible_ids(&defs);
    let rows = pcb.grid_zones.len();
    let mut sel = st.grid_sel;
    let mut toggled = None;
    {
        let zones = &pcb.grid_zones;
        Table::new("pcb_grid_zones", &[])
            .columns(&mut saved.set, &defs)
            .row_h(ZONE_ROW_H)
            .height(ZONE_ROW_H + 6.0 + ZONE_ROWS as f32 * ZONE_ROW_H)
            .show(
                ui,
                rows,
                &mut sel,
                &mut |ui, i, col, rect, _| {
                    let z = &zones[i];
                    match ids[col].as_str() {
                        "on" => {
                            let mut on = z.on;
                            if cell_ui(ui, rect).checkbox(&mut on, "").changed() {
                                toggled = Some((i, on));
                            }
                        }
                        "name" => cell_text(ui, rect, &z.name, ui_kit::pal::TEXT),
                        "type" => cell_text(ui, rect, if z.kind == GridKind::Polar { "Polar" } else { "Cartesian" }, ui_kit::pal::TEXT),
                        "step" => cell_text(ui, rect, &step_text(z, mm), ui_kit::pal::TEXT),
                        _ => cell_text(ui, rect, &area_text(&z.area), ui_kit::pal::TEXT),
                    }
                },
                &mut |_, _| {},
            );
    }
    saved.end(ui);
    if sel != st.grid_sel {
        // A new row: the pick (if any) belongs to the old one.
        st.grid_pick = None;
    }
    st.grid_sel = sel;
    if let Some((i, on)) = toggled {
        pcb.grid_zones[i].on = on;
        changed = true;
    }
    if rows == 0 {
        ui.weak("No grid zones. The board's global grid applies everywhere; add a zone to give an area its own grid.");
    }

    // The selected zone's details.
    let Some(i) = st.grid_sel else {
        return changed;
    };
    ui.add_space(4.0);
    let rooms: Vec<String> = pcb.rooms.iter().map(|r| r.name.clone()).collect();
    let pick_active = st.grid_pick == Some(i);
    // The board's grid origin, for a zone switched to its own origin (taken before `z` borrows the zones).
    let board_origin = grid_zones::zone_origin(pcb, &pcb.grid_zones[i]);
    let board_origin = pt_from_mm_f32([board_origin.x, board_origin.y]);
    let board_box: (Pt, Pt) = pcb.board_bounds().unwrap_or(([Nm::ZERO, Nm::ZERO], [pcb.board_w, pcb.board_h]));
    let z = &mut pcb.grid_zones[i];

    ui_kit::prop_row(ui, "Name", |ui| {
        changed |= ui.add(egui::TextEdit::singleline(&mut z.name).desired_width(140.0)).changed();
    });
    ui_kit::prop_row(ui, "Type", |ui| {
        let before = z.kind;
        ui_kit::combo(
            ui,
            "gz_kind",
            if z.kind == GridKind::Polar { "Polar" } else { "Cartesian" },
            ui_kit::ComboW::Medium,
            |ui| {
                ui.selectable_value(&mut z.kind, GridKind::Cartesian, "Cartesian");
                ui.selectable_value(&mut z.kind, GridKind::Polar, "Polar");
            },
        );
        changed |= z.kind != before;
    });
    match z.kind {
        GridKind::Cartesian => {
            ui_kit::prop_row(ui, "Step X", |ui| {
                changed |= len_drag(ui, mm, &mut z.step);
            });
            ui_kit::prop_row(ui, "Step Y", |ui| {
                changed |= len_drag(ui, mm, &mut z.step_y);
            });
        }
        GridKind::Polar => {
            ui_kit::prop_row(ui, "Radial step", |ui| {
                changed |= len_drag(ui, mm, &mut z.step);
            });
            ui_kit::prop_row(ui, "Angular step", |ui| {
                changed |= ui
                    .add(egui::DragValue::new(&mut z.angle_deg).speed(0.1).range(0.1..=180.0).suffix("°"))
                    .changed();
            });
        }
    }
    ui_kit::prop_row(ui, "Colour", |ui| {
        let mut c = Color32::from_rgba_unmultiplied(z.color[0], z.color[1], z.color[2], z.color[3]);
        if ui_kit::colour_pick(ui, &mut c, egui::color_picker::Alpha::BlendOrAdditive) {
            z.color = c.to_srgba_unmultiplied();
            changed = true;
        }
    });

    // Area: the whole board, a rectangle given by two corners (or picked on the board), or a room.
    let kind_now = match z.area {
        GridArea::Board => 0,
        GridArea::Rect { .. } => 1,
        GridArea::Room(_) => 2,
    };
    let mut kind = kind_now;
    ui_kit::prop_row(ui, "Area", |ui| {
        ui_kit::combo(ui, "gz_area", area_text(&z.area), ui_kit::ComboW::Medium, |ui| {
            ui.selectable_value(&mut kind, 0, "Whole board");
            ui.selectable_value(&mut kind, 1, "Rectangle");
            ui.selectable_value(&mut kind, 2, "Room");
        });
    });
    if kind != kind_now {
        z.area = match kind {
            0 => GridArea::Board,
            // A new rectangle starts as the whole board's box.
            1 => GridArea::Rect {
                a: board_box.0,
                b: board_box.1,
            },
            _ => GridArea::Room(rooms.first().cloned().unwrap_or_default()),
        };
        changed = true;
    }
    match &mut z.area {
        GridArea::Board => {}
        GridArea::Rect { a, b } => {
            ui_kit::prop_row(ui, "Corner 1", |ui| {
                changed |= point_drag(ui, mm, a);
            });
            ui_kit::prop_row(ui, "Corner 2", |ui| {
                changed |= point_drag(ui, mm, b);
            });
            ui_kit::prop_row(ui, "", |ui| {
                let label = if pick_active { "Picking..." } else { "Pick" };
                if ui.button(label).on_hover_text("Then drag a rectangle on the board").clicked() {
                    st.grid_pick = if pick_active { None } else { Some(i) };
                }
            });
        }
        GridArea::Room(name) => {
            ui_kit::prop_row(ui, "Room", |ui| {
                ui_kit::combo(ui, "gz_room", name.clone(), ui_kit::ComboW::Medium, |ui| {
                    for r in &rooms {
                        if ui.selectable_label(name == r, r).clicked() && name != r {
                            *name = r.clone();
                            changed = true;
                        }
                    }
                });
            });
            if rooms.is_empty() {
                ui.weak("The board has no rooms yet.");
            }
        }
    }

    // Origin: the board's grid origin, or the zone's own (the polar centre).
    let mut own = z.origin.is_some();
    ui_kit::prop_row(ui, "Board origin", |ui| {
        if ui.checkbox(&mut own, "").changed() {
            changed = true;
        }
    });
    if !own {
        z.origin = None;
    } else if z.origin.is_none() {
        z.origin = Some(board_origin);
        changed = true;
    }
    if let Some(o) = &mut z.origin {
        let label = if z.kind == GridKind::Polar { "Centre" } else { "Origin" };
        ui_kit::prop_row(ui, label, |ui| {
            changed |= point_drag(ui, mm, o);
        });
    }
    changed
}
