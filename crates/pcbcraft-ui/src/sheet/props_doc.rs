//! The document options of a schematic sheet: what the Properties panel shows when nothing is selected
//! (Selection Filter, General, Page Options, Parameters, Sheet Information).
use super::panels::FILTERS;
use super::title_block;
use super::{LenUnit, SheetState};
use crate::model::*;
use crate::ui_kit::{self, pal};
use eframe::egui::{self, Align, Layout, RichText, Ui};

/// One page setting a sheet may override. It shows and edits the value the sheet uses (its override, else the
/// template's `base`); a sheet that overrides shows a Reset button that drops the override. True when it changed.
fn overridable<T: Clone>(ui: &mut Ui, ov: &mut Option<T>, base: &T, edit: impl FnOnce(&mut Ui, &mut T) -> bool) -> bool {
    let mut v = ov.clone().unwrap_or_else(|| base.clone());
    let mut changed = false;
    ui.horizontal(|ui| {
        if edit(ui, &mut v) {
            *ov = Some(v);
            changed = true;
        }
        if ov.is_some() && ui_kit::small_bordered_button(ui, "Reset").on_hover_text("Use the template's value").clicked() {
            *ov = None;
            changed = true;
        }
    });
    changed
}

/// Switches the paper mode of a sheet. Custom starts from the size of the standard paper (and keeps the size
/// it had before); Template takes the paper of the sheet's template. True: the sheet changed.
fn set_page_mode(sheet: &mut Sheet, st: &SheetState, mode: PageMode) -> bool {
    sheet.page_mode = mode;
    match mode {
        PageMode::Custom => {
            if sheet.custom_size.is_none() {
                let (w, h) = paper_mm(&sheet.paper);
                sheet.custom_size = Some([w, h]);
            }
        }
        PageMode::Template => {
            if let Some(c) = st.template_choices.iter().find(|c| Some(c.name.as_str()) == st.template_current.as_deref()) {
                sheet.paper = c.paper.clone();
            }
        }
        PageMode::Standard => {}
    }
    true
}

/// The Template combo of the Page Options: the sheet templates of the project and of the library. A library
/// item the project does not have yet is copied in by the app (`SheetState::template_import`). True: changed.
fn template_combo(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState) -> bool {
    let mut changed = false;
    let current = st.template_current.clone();
    let choices = st.template_choices.clone();
    let mut import = None;
    crate::ui_kit::combo(
        ui,
        "sheet_template",
        current.clone().unwrap_or_else(|| "Built-in block".into()),
        crate::ui_kit::ComboW::Medium,
        |ui| {
            for c in &choices {
                if ui.selectable_label(current.as_deref() == Some(c.name.as_str()), &c.name).clicked() {
                    match c.doc {
                        Some(id) => {
                            sheet.template = Some(id);
                            sheet.paper = c.paper.clone();
                            changed = true;
                        }
                        None => import = Some(c.name.clone()),
                    }
                }
            }
        },
    );
    if choices.is_empty() {
        ui.weak("No sheet template in the project or the library");
    }
    st.template_import = import;
    changed
}

/// The document options shown when nothing is selected: the selection filter, General (units, grid,
/// borders, colours) and Page Options. The document's parameters are in the Parameters pane.
pub(super) fn document_options(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, units_mm: &mut bool) -> bool {
    let mut changed = false;
    let lu = LenUnit::of(*units_mm);
    let um = st.unit_mm();
    // The project's template (what the sheet's overrides are compared with) and whether the sheet draws a block from it.
    // The project's template when the project has one; else the built-in block, whose frame follows the sheet's zones.
    let has_block = st.title_block.is_some();
    let base = if has_block {
        st.tpl_base.clone()
    } else {
        title_block::builtin_base(sheet.show_zones, [sheet.zones_h, sheet.zones_v])
    };
    let others = sheet.wires.len() + sheet.labels.len();
    ui.horizontal(|ui| {
        ui.label("Document Options");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.weak(format!("Components (and {others} more)"));
        });
    });
    ui.add_space(4.0);
    ui_kit::section(ui, "Selection Filter", &mut st.sections[0]);
    if st.sections[0] {
        let all = st.filter.iter().all(|f| *f);
        let mut items: Vec<(&str, bool)> = vec![(if all { "All - On" } else { "All - Off" }, all)];
        items.extend(FILTERS.iter().enumerate().map(|(i, f)| (*f, st.filter[i])));
        match ui_kit::chip_grid(ui, &items) {
            Some(0) => st.filter = [!all; 12],
            Some(i) => st.filter[i - 1] = !st.filter[i - 1],
            None => {}
        }
        ui.add_space(4.0);
    }
    ui_kit::section(ui, "General", &mut st.sections[1]);
    if st.sections[1] {
        ui_kit::prop_row(ui, "Units", |ui| {
            let mut idx = if *units_mm { 0 } else { 1 };
            let shown = if *units_mm { "mm" } else { "in" };
            let picked = ui_kit::combo(ui, "sh_units", shown, ui_kit::ComboW::Medium, |ui| {
                let a = ui.selectable_value(&mut idx, 0, "mm").changed();
                let b = ui.selectable_value(&mut idx, 1, "in").changed();
                a || b
            });
            if picked.inner == Some(true) {
                *units_mm = idx == 0;
            }
        });
        ui_kit::prop_row(ui, "1 U =", |ui| {
            changed |= overridable(ui, &mut sheet.page.unit_mm, &base.unit_mm, |ui, v| ui_kit::unit_size_row(ui, lu, v));
        });
        ui_kit::prop_row(ui, "Visible Grid", |ui| {
            ui.label(lu.fmt(sheet.grid, um));
            changed |= ui_kit::eye_toggle(ui, &mut sheet.show_grid);
        });
        ui_kit::prop_row(ui, "Snap Grid", |ui| {
            changed |= ui.checkbox(&mut sheet.snap, "").changed();
            crate::ui_kit::combo(ui, "snapgrid", lu.fmt(sheet.grid, um), crate::ui_kit::ComboW::Medium, |ui| {
                for g in super::hud::GRIDS {
                    changed |= ui.selectable_value(&mut sheet.grid, g, lu.fmt(g, um)).changed();
                }
            });
        });
        ui_kit::prop_row(ui, "", |ui| {
            changed |= ui.checkbox(&mut sheet.hotspot_snap, "").changed();
            ui.add(egui::Label::new("Snap to Hotspots").wrap())
                .on_hover_text("Snap to Electrical Object Hotspots");
        });
        ui_kit::prop_row(ui, "Snap Distance", |ui| {
            changed |= overridable(ui, &mut sheet.page.snap_distance, &base.snap_distance, |ui, v| {
                let mut shown = lu.to_shown(*v, um);
                let r = ui.add(
                    egui::DragValue::new(&mut shown)
                        .range(0.0..=1000.0)
                        .speed(lu.speed(um))
                        .max_decimals(3)
                        .suffix(lu.suffix()),
                );
                if r.changed() {
                    *v = lu.to_sub(shown, um);
                }
                r.changed()
            });
        });
        ui_kit::prop_row(ui, "Document Font", |ui| {
            changed |= overridable(ui, &mut sheet.page.font, &base.font, |ui, v| {
                let label = if v.eq_ignore_ascii_case("mono") { "Mono" } else { "Default" };
                let mut c = false;
                crate::ui_kit::combo(ui, "doc_font", label, crate::ui_kit::ComboW::Medium, |ui| {
                    c |= ui.selectable_value(v, String::new(), "Default").changed();
                    c |= ui.selectable_value(v, "Mono".to_string(), "Mono").changed();
                });
                c
            });
        });
        ui_kit::prop_row(ui, "Sheet Border", |ui| {
            changed |= ui.checkbox(&mut sheet.show_border, "").changed();
            // The frame and zone colour: this sheet's, else the template's (black when neither has one).
            changed |= overridable(
                ui,
                &mut sheet.page.border_color,
                &base.border_color.unwrap_or([0, 0, 0]),
                ui_kit::colour_pick_rgb,
            );
        });
        ui_kit::prop_row(ui, "Sheet Color", |ui| {
            changed |= ui_kit::colour_pick_rgb(ui, &mut sheet.sheet_color);
        });
        ui.add_space(4.0);
    }
    ui_kit::section(ui, "Page Options", &mut st.sections[2]);
    if st.sections[2] {
        ui_kit::sub_title(ui, "Formatting and Size");
        let mut mode = match sheet.page_mode {
            PageMode::Template => 0,
            PageMode::Standard => 1,
            PageMode::Custom => 2,
        };
        if ui_kit::segmented(ui, &["Template", "Standard", "Custom"], &mut mode) {
            let next = [PageMode::Template, PageMode::Standard, PageMode::Custom][mode];
            changed |= set_page_mode(sheet, st, next);
        }
        ui.add_space(4.0);
        match sheet.page_mode {
            PageMode::Template => {
                ui_kit::prop_row(ui, "Template", |ui| changed |= template_combo(ui, sheet, st));
            }
            PageMode::Standard => {
                ui_kit::prop_row(ui, "Sheet Size", |ui| {
                    crate::ui_kit::combo(ui, "paper", sheet.paper.clone(), crate::ui_kit::ComboW::Medium, |ui| {
                        for (n, _, _) in PAPER_SIZES {
                            if ui.selectable_label(sheet.paper == n, n).clicked() {
                                sheet.paper = n.to_string();
                                changed = true;
                            }
                        }
                    });
                });
            }
            PageMode::Custom => {}
        }
        // The orientation follows the page size; a Template page takes its size from the template.
        let (ow, oh) = sheet.paper_size_mm();
        let mut landscape = ow >= oh;
        ui_kit::prop_row(ui, "Orientation", |ui| {
            let shown = if landscape { "Landscape" } else { "Portrait" };
            ui.add_enabled_ui(sheet.page_mode != PageMode::Template, |ui| {
                let picked = ui_kit::combo(ui, "doc_orient", shown, ui_kit::ComboW::Medium, |ui| {
                    let a = ui.selectable_value(&mut landscape, true, "Landscape").changed();
                    let b = ui.selectable_value(&mut landscape, false, "Portrait").changed();
                    a || b
                });
                if picked.inner == Some(true) {
                    changed |= set_orientation(sheet, landscape);
                }
            });
        });
        if sheet.page_mode == PageMode::Custom {
            // The custom paper is stored in mm; it is shown and typed in the display unit.
            let [cw, ch] = sheet.custom_size.unwrap_or_else(|| {
                let (w, h) = paper_mm(&sheet.paper);
                [w, h]
            });
            let mut size = [cw, ch];
            for (i, label) in ["Width", "Height"].into_iter().enumerate() {
                ui_kit::prop_row(ui, label, |ui| {
                    let mut shown = lu.mm_to_shown(size[i]);
                    let r = ui.add(
                        egui::DragValue::new(&mut shown)
                            .range(10.0..=5000.0)
                            .speed(if lu == LenUnit::Mm { 0.1 } else { 0.005 })
                            .max_decimals(3)
                            .suffix(lu.suffix()),
                    );
                    if r.changed() {
                        size[i] = lu.shown_to_mm(shown).max(1.0);
                        sheet.custom_size = Some(size);
                        changed = true;
                    }
                });
            }
        } else {
            let (w, h) = sheet.paper_size_mm();
            let paper_text = |mm_len: f32| match lu {
                LenUnit::Mm => crate::units::len_label(mm_len as f64, true),
                LenUnit::Inch => format!("{:.2}in", lu.mm_to_shown(mm_len)),
            };
            ui_kit::prop_row(ui, "Width", |ui| {
                ui.label(paper_text(w));
                ui.label("Height:");
                ui.label(paper_text(h));
            });
        }
        ui.add_space(4.0);
        ui_kit::sub_title(ui, "Margin and Zones");
        // Without a project template the sheet's own zone fields are the base of the frame and set the zones.
        if !has_block {
            ui_kit::prop_row(ui, "Show Zones", |ui| changed |= ui.checkbox(&mut sheet.show_zones, "").changed());
            ui_kit::prop_row(ui, "Vertical", |ui| {
                changed |= ui.add(egui::DragValue::new(&mut sheet.zones_v).range(1..=26)).changed()
            });
            ui_kit::prop_row(ui, "Horizontal", |ui| {
                changed |= ui.add(egui::DragValue::new(&mut sheet.zones_h).range(1..=32)).changed()
            });
        }
        // The frame, margin, zones and block position come from the template (or the built-in block), unless this sheet overrides them.
        ui_kit::prop_row(ui, "Frame", |ui| {
            changed |= overridable(ui, &mut sheet.page.frame, &base.frame_style(), |ui, v| {
                let mut c = false;
                ui_kit::combo(ui, "doc_frame", v.label(), ui_kit::ComboW::Medium, |ui| {
                    for s in FrameStyle::ALL {
                        c |= ui.selectable_value(v, s, s.label()).changed();
                    }
                });
                c
            });
        });
        let base_margin = base
            .margin
            .unwrap_or(if base.frame_style() == FrameStyle::Zones { INNER_INSET } else { OUTER_INSET });
        ui_kit::prop_row(ui, "Margin", |ui| {
            changed |= overridable(ui, &mut sheet.page.margin, &base_margin, |ui, v| {
                let mut shown = lu.tpl_to_shown(*v);
                let r = ui.add(
                    egui::DragValue::new(&mut shown)
                        .range(lu.tpl_to_shown(16.0)..=lu.tpl_to_shown(200.0))
                        .speed(lu.tpl_speed())
                        .max_decimals(3)
                        .suffix(lu.suffix()),
                );
                if r.changed() {
                    *v = lu.tpl_from_shown(shown);
                }
                r.changed()
            });
        });
        if has_block {
            ui_kit::prop_row(ui, "Zones", |ui| {
                changed |= overridable(ui, &mut sheet.page.zones, &[base.zones_h, base.zones_v], |ui, z| {
                    let cols = ui.add(egui::DragValue::new(&mut z[0]).range(1..=26).prefix("cols ")).changed();
                    let rows = ui.add(egui::DragValue::new(&mut z[1]).range(1..=26).prefix("rows ")).changed();
                    cols || rows
                });
            });
        }
        ui.add_space(4.0);
        ui.label("Grid origin");
        changed |= overridable(ui, &mut sheet.page.grid_origin, &base.grid_origin, ui_kit::origin_grid);
        ui.add_space(4.0);
        ui.label("Title block corner");
        changed |= overridable(ui, &mut sheet.page.sheet_corner, &base.sheet_corner, |ui, a| {
            ui_kit::corner_grid(ui, "doc_block_corner", a)
        });
        ui_kit::prop_row(ui, "Show title block", |ui| {
            changed |= overridable(ui, &mut sheet.page.show_title_block, &true, |ui, v| ui.checkbox(v, "").changed());
        });
        if has_block {
            ui.weak("The block's content (texts, lines, size) is designed in the sheet template.");
        } else {
            ui.weak("No sheet template in the project: the built-in block. A sheet template replaces it.");
        }
        ui_kit::prop_row(ui, "Origin", |ui| {
            crate::ui_kit::combo(
                ui,
                "origin",
                if sheet.origin_upper { "Upper Left" } else { "Bottom Left" },
                crate::ui_kit::ComboW::Medium,
                |ui| {
                    changed |= ui.selectable_value(&mut sheet.origin_upper, true, "Upper Left").changed();
                    changed |= ui.selectable_value(&mut sheet.origin_upper, false, "Bottom Left").changed();
                },
            );
        });
    }
    if ui_kit::section_mem(ui, "Document › Parameters", "Parameters") {
        ui_kit::in_form(ui, |ui| {
            if sheet.params.is_empty() {
                ui.weak("No document parameters. The title block takes its values from the project.");
            } else {
                egui::Grid::new("doc_params").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label(RichText::new("Name").color(pal::WEAK));
                    ui.label(RichText::new("Value").color(pal::WEAK));
                    ui.end_row();
                    for (name, value) in sheet.params.iter_mut() {
                        ui.label(name.as_str());
                        changed |= ui.add(egui::TextEdit::singleline(value).desired_width(ui_kit::FORM_VALUE_W)).changed();
                        ui.end_row();
                    }
                });
            }
        });
        ui.weak("Project parameters are edited in the Parameters pane.");
    }
    if ui_kit::section_mem(ui, "Document › Sheet Information", "Sheet Information") {
        let parts = sheet.parts.len().to_string();
        let wires = sheet.wires.len().to_string();
        ui_kit::prop_row(ui, "Parts", |ui| {
            ui.add_enabled(false, egui::Label::new(parts));
        });
        // The project's nets and this sheet's ERC violations are counted by the last validation.
        let (nets, erc) = match st.checks {
            Some((n, e)) => (n.to_string(), e.to_string()),
            None => ("—".to_string(), "—".to_string()),
        };
        ui_kit::prop_row(ui, "Nets", |ui| {
            ui.add_enabled(false, egui::Label::new(nets))
                .on_hover_text("Nets of the project at the last validation");
        });
        ui_kit::prop_row(ui, "Wires", |ui| {
            ui.add_enabled(false, egui::Label::new(wires));
        });
        ui_kit::prop_row(ui, "ERC violations", |ui| {
            ui.add_enabled(false, egui::Label::new(erc));
            if ui_kit::small_bordered_button(ui, "Browse")
                .on_hover_text("Validate the project and open the Messages pane")
                .clicked()
            {
                st.browse_messages = true;
            }
        });
    }
    changed
}

/// The page size turned to the orientation: the longer side is the width for Landscape, the height otherwise.
pub(super) fn oriented_size(w: f32, h: f32, landscape: bool) -> [f32; 2] {
    let (long, short) = (w.max(h), w.min(h));
    if landscape {
        [long, short]
    } else {
        [short, long]
    }
}

/// Turns the page of a sheet to Landscape or Portrait. A standard paper has no orientation of its own, so a
/// Standard page becomes a Custom page of the same size turned. True: the sheet changed.
fn set_orientation(sheet: &mut Sheet, landscape: bool) -> bool {
    let (w, h) = sheet.paper_size_mm();
    sheet.page_mode = PageMode::Custom;
    sheet.custom_size = Some(oriented_size(w, h, landscape));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orientation_puts_the_long_side_first_for_landscape() {
        assert_eq!(oriented_size(210.0, 297.0, true), [297.0, 210.0]);
        assert_eq!(oriented_size(297.0, 210.0, false), [210.0, 297.0]);
        assert_eq!(oriented_size(297.0, 210.0, true), [297.0, 210.0], "already landscape: unchanged");
    }
}
