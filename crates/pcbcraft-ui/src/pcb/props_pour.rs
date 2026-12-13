//! Properties of Polygon Pours: one pour or several at once. Sections:
//! Actions, Properties (Name, Layer, Priority, Area), Net Information (Net and the Classes table), Fill (fill
//! mode, hatch track and grid, pad connection, island and dead copper rules) and Outline Vertices (one pour only).
//! Values that differ between the selected pours show "—"; an edit sets that field on all of them. Every edit
//! refills the pours (`board::pour::fill_all`), so the copper follows the panel.

use super::props_classes::{self, ClassOf};
use super::props_track::{layer_combo, len_field, net_combo, net_options};
use super::PcbSel;
use super::PcbState;
use crate::board::pour;
use crate::model::*;
use crate::ui_kit::mixed::{common, MixedCheck, MixedChoice, MixedF32, MixedText, MIXED};
use crate::ui_kit::section_mem;
use crate::ui_kit::table;
use crate::ui_kit::{self, pal};
use crate::units::{Nm, Pt};
use eframe::egui::{self, RichText, Ui};

/// Hatch track and grid (mm) a pour gets when it is switched to Hatched.
const HATCH_TRACK_MM: f32 = 0.3;
const HATCH_GRID_MM: f32 = 1.0;

/// The fill modes the Fill Mode combo offers (`PourFill` without its values).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FillKind {
    Solid,
    Hatched,
    NoFill,
}

/// The kind of a fill mode.
pub fn fill_kind(f: &PourFill) -> FillKind {
    match f {
        PourFill::Solid => FillKind::Solid,
        PourFill::Hatched { .. } => FillKind::Hatched,
        PourFill::None => FillKind::NoFill,
    }
}

/// Track width and grid of a hatched fill.
pub fn hatch_of(f: &PourFill) -> Option<(Nm, Nm)> {
    match f {
        PourFill::Hatched { track, grid } => Some((*track, *grid)),
        _ => None,
    }
}

/// Indexes of the selected pours, when every selected object is an existing pour.
pub fn pour_indices(pcb: &Pcb, sels: &[PcbSel]) -> Option<Vec<usize>> {
    let v: Vec<usize> = sels
        .iter()
        .map(|s| match s {
            PcbSel::Pour(i) if *i < pcb.pours.len() => Some(*i),
            _ => None,
        })
        .collect::<Option<Vec<usize>>>()?;
    (!v.is_empty()).then_some(v)
}

/// Moves every corner of an outline by `d`.
pub fn move_outline(outline: &mut [Pt], d: Pt) {
    for p in outline.iter_mut() {
        p[0] += d[0];
        p[1] += d[1];
    }
}

/// New fill order after Bring to front (`to_front`: the pour fills first, so it keeps its copper
/// where pours overlap) or Send to back (it fills last). Lower numbers fill first. Returns the
/// priority of every pour, in order.
pub fn reorder(priorities: &[u32], idx: usize, to_front: bool) -> Vec<u32> {
    if to_front {
        priorities
            .iter()
            .enumerate()
            .map(|(j, p)| if j == idx { 0 } else { p.saturating_add(1) })
            .collect()
    } else {
        let top = priorities.iter().copied().max().unwrap_or(0).saturating_add(1);
        priorities.iter().enumerate().map(|(j, p)| if j == idx { top } else { *p }).collect()
    }
}

/// Sets the fill mode of pour `p`. A pour that becomes hatched gets the default track and grid; one that is
/// already hatched keeps its values.
pub fn set_fill_kind(p: &mut Pour, kind: FillKind) {
    p.fill_mode = match kind {
        FillKind::Solid => PourFill::Solid,
        FillKind::NoFill => PourFill::None,
        FillKind::Hatched => match hatch_of(&p.fill_mode) {
            Some(_) => p.fill_mode.clone(),
            None => PourFill::Hatched {
                track: Nm::from_mm_f32(HATCH_TRACK_MM),
                grid: Nm::from_mm_f32(HATCH_GRID_MM),
            },
        },
    };
}

/// Read-only value row: the value in the weak colour.
fn read_row(ui: &mut Ui, label: &str, text: &str) {
    ui_kit::prop_row(ui, label, |ui| {
        ui.label(RichText::new(text).color(pal::WEAK));
    });
}

/// The Properties panel for the pours `idx` (indexes of pours, all valid). Returns true when the board changed.
pub fn form(ui: &mut Ui, pcb: &mut Pcb, st: &PcbState, idx: &[usize], mm: bool, disp: Pt) -> bool {
    let single = idx.len() == 1;
    let first = idx[0];
    let copper: Vec<Layer> = pcb.bar_layers().into_iter().filter(|l| l.is_copper()).collect();
    let opts = net_options(pcb);
    let mut changed = false;
    let mut repour = false;
    let mut order: Option<bool> = None;

    ui.horizontal(|ui| {
        ui.label(ui_kit::bold_text("Polygon Pour"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let text = if single {
                pcb.pours[first].name.clone()
            } else {
                format!("{} selected", idx.len())
            };
            ui.weak(text);
        });
    });
    ui.separator();

    if section_mem(ui, "Pour › Actions", "Actions") {
        const GROUP: [&str; 6] = ["Repour", "Shelve", "Assign net", "Bring to front", "Send to back", "Modify"];
        ui.horizontal_wrapped(|ui| {
            if ui_kit::fit_button(ui, "Repour", &GROUP).clicked() {
                repour = true;
            }
            ui_kit::fit_button_enabled(ui, false, "Shelve", &GROUP).on_hover_text("Not supported by the pour fill yet");
            ui_kit::fit_button_enabled(ui, false, "Assign net", &GROUP).on_hover_text("Use the Net box below");
            if ui_kit::fit_button(ui, "Bring to front", &GROUP).clicked() {
                order = Some(true);
            }
            if ui_kit::fit_button(ui, "Send to back", &GROUP).clicked() {
                order = Some(false);
            }
            ui_kit::fit_button_enabled(ui, false, "Modify", &GROUP).on_hover_text("Edit the corners in Outline Vertices");
        });
    }

    // A locked pour keeps its outline and settings (Repour and the order still work): only its Lock flag changes.
    let lock_now = common(idx.iter().map(|&i| pcb.pours[i].locked));
    if let Some(on) = ui_kit::lock_row_mixed(ui, lock_now) {
        for &i in idx {
            pcb.pours[i].locked = on;
        }
        changed = true;
    }
    ui.add_enabled_ui(lock_now != Some(true), |ui| {
        if section_mem(ui, "Pour › Properties", "Properties") {
            let name_now = common(idx.iter().map(|&i| pcb.pours[i].name.clone()));
            ui_kit::prop_row(ui, "Name", |ui| {
                if let Some(n) = MixedText::new("pour_name", name_now.as_deref()).show(ui) {
                    for &i in idx {
                        pcb.pours[i].name = n.clone();
                    }
                    changed = true;
                }
            });
            let layer_now = common(idx.iter().map(|&i| pcb.pours[i].layer));
            ui_kit::prop_row(ui, "Layer", |ui| {
                if let Some(l) = layer_combo(ui, "pour_layer", layer_now, &copper, st) {
                    for &i in idx {
                        pcb.pours[i].layer = l;
                    }
                    changed = true;
                }
            });
            let prio_now = common(idx.iter().map(|&i| pcb.pours[i].priority));
            ui_kit::prop_row(ui, "Priority", |ui| {
                if let Some(v) = MixedF32::new("pour_prio", prio_now.map(|p| p as f32)).decimals(0).range(0.0, 999.0).show(ui) {
                    for &i in idx {
                        pcb.pours[i].priority = v.max(0.0).round() as u32;
                    }
                    changed = true;
                }
            });
            // Area: the copper area when the pours agree, "—" when they differ.
            let area_now = common(idx.iter().map(|&i| format!("{:.3} sq.mm", pour::filled_area_mm2(&pcb.pours[i]))));
            read_row(ui, "Area", area_now.as_deref().unwrap_or(MIXED));
        }

        if section_mem(ui, "Pour › Net Information", "Net Information") {
            let net_now = common(idx.iter().map(|&i| pcb.pours[i].net));
            ui_kit::prop_row(ui, "Net", |ui| {
                if let Some(n) = net_combo(ui, "pour_net", net_now, &opts) {
                    for &i in idx {
                        pcb.pours[i].net = n;
                    }
                    changed = true;
                }
            });
            match net_now {
                Some(n) => {
                    let rows = props_classes::rows(pcb, ClassOf::Net(n));
                    props_classes::show(ui, &rows);
                }
                None => {
                    ui.weak("The selected pours are on different nets");
                }
            }
        }

        if section_mem(ui, "Pour › Fill", "Fill") {
            let kind_now = common(idx.iter().map(|&i| fill_kind(&pcb.pours[i].fill_mode)));
            let kinds = [
                (FillKind::Solid, "Solid".to_string()),
                (FillKind::Hatched, "Hatched".to_string()),
                (FillKind::NoFill, "None".to_string()),
            ];
            ui_kit::prop_row(ui, "Fill Mode", |ui| {
                if let Some(k) = MixedChoice::new("pour_fill", kind_now, &kinds).show(ui) {
                    for &i in idx {
                        set_fill_kind(&mut pcb.pours[i], k);
                    }
                    changed = true;
                }
            });
            if kind_now == Some(FillKind::Hatched) {
                let track_now = common(idx.iter().filter_map(|&i| hatch_of(&pcb.pours[i].fill_mode).map(|h| h.0)));
                let grid_now = common(idx.iter().filter_map(|&i| hatch_of(&pcb.pours[i].fill_mode).map(|h| h.1)));
                ui_kit::prop_row(ui, "Track Width", |ui| {
                    if let Some(t) = len_field(ui, "pour_track", track_now, mm, true, ui_kit::FORM_VALUE_W) {
                        for &i in idx {
                            if let PourFill::Hatched { track, .. } = &mut pcb.pours[i].fill_mode {
                                *track = t;
                            }
                        }
                        changed = true;
                    }
                });
                ui_kit::prop_row(ui, "Grid", |ui| {
                    if let Some(g) = len_field(ui, "pour_grid", grid_now, mm, true, ui_kit::FORM_VALUE_W) {
                        for &i in idx {
                            if let PourFill::Hatched { grid, .. } = &mut pcb.pours[i].fill_mode {
                                *grid = g;
                            }
                        }
                        changed = true;
                    }
                });
            }
            let pads: Vec<(PadConnect, String)> = PadConnect::ALL.iter().map(|p| (*p, p.name().to_string())).collect();
            let pad_now = common(idx.iter().map(|&i| pcb.pours[i].pad_connect));
            ui_kit::prop_row(ui, "Pad Connection", |ui| {
                if let Some(p) = MixedChoice::new("pour_pad_connect", pad_now, &pads).show(ui) {
                    for &i in idx {
                        pcb.pours[i].pad_connect = p;
                    }
                    changed = true;
                }
            });
            let isl_now = common(idx.iter().map(|&i| pcb.pours[i].min_area_mm2));
            ui_kit::prop_row(ui, "Remove Islands < Area", |ui| {
                if let Some(v) = MixedF32::new("pour_isl_area", isl_now.map(|a| a as f32))
                    .suffix(" sq.mm")
                    .decimals(3)
                    .range(0.0, 1.0e6)
                    .show(ui)
                {
                    for &i in idx {
                        pcb.pours[i].min_area_mm2 = v.max(0.0) as f64;
                    }
                    changed = true;
                }
            });
            let nopad_now = common(idx.iter().map(|&i| pcb.pours[i].remove_islands));
            ui_kit::prop_row(ui, "Remove Islands w/o Net Pad", |ui| {
                if let Some(v) = MixedCheck::new("pour_isl_nopad", nopad_now).show(ui) {
                    for &i in idx {
                        pcb.pours[i].remove_islands = v;
                    }
                    changed = true;
                }
            });
            let dead_now = common(idx.iter().map(|&i| pcb.pours[i].remove_dead));
            ui_kit::prop_row(ui, "Remove Dead Copper", |ui| {
                // Drops islands that touch no other copper of their net, at each refill.
                if let Some(v) = MixedCheck::new("pour_dead", dead_now).show(ui) {
                    for &i in idx {
                        pcb.pours[i].remove_dead = v;
                    }
                    changed = true;
                }
            });
        }

        if single && section_mem(ui, "Pour › Outline Vertices", "Outline Vertices") {
            let q = &mut pcb.pours[first];
            // One row per corner: its index and its X / Y (edited together). The vertex order is the outline:
            // no sort, only the column chooser. The arc angle is not in the pour core yet.
            let defs = [
                table::ColumnDef::new("index", "Index", true, 56.0).locked(),
                table::ColumnDef::new("xy", "X / Y", true, 200.0),
                table::ColumnDef::new("arc", "Arc Angle (Neg=CW)", true, 150.0),
            ];
            let mut saved = table::SavedColumns::load(ui.ctx(), "pour_vertex_table", &defs);
            let ids = saved.set.visible_ids(&defs);
            let mut sel = None;
            crate::ui_kit::in_form(ui, |ui| {
                table::Table::new("pour_vertex_table", &[])
                    .not_selectable()
                    .max_body(160.0)
                    .columns(&mut saved.set, &defs)
                    .show(
                        ui,
                        q.outline.len(),
                        &mut sel,
                        &mut |ui, row, col, rect, _| match ids[col].as_str() {
                            "index" => table::cell_text(ui, rect, &row.to_string(), pal::TEXT),
                            "xy" => {
                                let mut cu = table::cell_ui(ui, rect);
                                changed |= super::origin::edit_xy(&mut cu, disp, &mut q.outline[row], mm);
                            }
                            _ => {
                                let mut cu = table::cell_ui(ui, rect);
                                cu.add_enabled(false, egui::Label::new("-")).on_hover_text("Not supported by the pour fill yet");
                            }
                        },
                        &mut |_, _| {},
                    )
            });
            saved.end(ui);
        }
    });

    if let Some(to_front) = order {
        let priorities: Vec<u32> = pcb.pours.iter().map(|p| p.priority).collect();
        let new = reorder(&priorities, first, to_front);
        for (p, v) in pcb.pours.iter_mut().zip(new) {
            p.priority = v;
        }
        changed = true;
    }
    if changed || repour {
        pour::fill_all(pcb);
    }
    changed || repour
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_outline_shifts_every_corner() {
        let mut o = vec![[Nm::from_mm(1.0), Nm::from_mm(2.0)], [Nm::from_mm(3.0), Nm::from_mm(2.0)]];
        move_outline(&mut o, [Nm::from_mm(0.5), Nm::from_mm(-1.0)]);
        assert_eq!(o[0], [Nm::from_mm(1.5), Nm::from_mm(1.0)]);
        assert_eq!(o[1], [Nm::from_mm(3.5), Nm::from_mm(1.0)]);
    }

    #[test]
    fn bring_to_front_fills_first_and_send_to_back_fills_last() {
        assert_eq!(reorder(&[0, 1, 2], 2, true), vec![1, 2, 0]);
        assert_eq!(reorder(&[0, 1, 2], 0, false), vec![3, 1, 2]);
        assert_eq!(reorder(&[5], 0, true), vec![0]);
    }

    #[test]
    fn fill_mode_keeps_hatch_values_only_while_hatched() {
        let mut p = Pour {
            fill_mode: PourFill::Hatched {
                track: Nm::from_mm(0.5),
                grid: Nm::from_mm(2.0),
            },
            ..test_pour()
        };
        set_fill_kind(&mut p, FillKind::Hatched);
        assert_eq!(hatch_of(&p.fill_mode), Some((Nm::from_mm(0.5), Nm::from_mm(2.0))));
        set_fill_kind(&mut p, FillKind::NoFill);
        assert_eq!(fill_kind(&p.fill_mode), FillKind::NoFill);
        set_fill_kind(&mut p, FillKind::Hatched);
        assert_eq!(hatch_of(&p.fill_mode), Some((Nm::from_mm(0.3), Nm::from_mm(1.0))), "default hatch");
        set_fill_kind(&mut p, FillKind::Solid);
        assert!(p.fill_mode.is_solid());
    }

    fn test_pour() -> Pour {
        Pour {
            locked: false,
            name: "P".into(),
            layer: Layer::Top,
            net: NetId::NONE,
            outline: vec![],
            priority: 0,
            remove_islands: true,
            min_area_mm2: 0.0,
            remove_dead: false,
            filled: vec![],
            fill_mode: PourFill::Solid,
            pad_connect: PadConnect::Rule,
        }
    }
}
