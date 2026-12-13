//! Properties of the sheet template editor (`view_template`), the panel at the right of the view: the sheet
//! (paper, frame, margin, zones), the title block (size, position on the sheet, coordinate origin), the selected
//! element, the parameters (the Parameter tool's list and the template's defaults), and Apply to sheets.

use super::canvas::{self, Sel, Tool};
use super::multi;
use super::TplView;
use crate::model::{FrameStyle, SheetTemplate, PAPER_SIZES};
use crate::sheet::title_block::TbSource;
use crate::ui_kit::table::{cell_ui, ColumnDef, ListOrder, SavedColumns, SortVal, Table, TABLE_ROW_H};
use crate::ui_kit::{self, prop_row};
use eframe::egui::{self, Color32, DragValue, TextEdit};

/// Labels of the buttons of this panel: they share one width.
const PROP_GROUP: &[&str] = &["Delete", "Replace file...", "Add to template", "Apply to sheets"];

/// The special parameters of the block, listed by the Parameter tool before the project's and the template's.
const SPECIALS: [&str; 7] = ["Title", "SheetNumber", "SheetTotal", "Date", "ProjectName", "Version", "Variant"];

/// Every parameter name the Parameter tool offers: the specials, the project's (Project Options > Parameters),
/// then the template's own defaults, without repeats.
pub(super) fn parameter_names(src: &TbSource, tpl: &SheetTemplate) -> Vec<String> {
    let mut out: Vec<String> = SPECIALS.iter().map(|s| s.to_string()).collect();
    let extra = src.values.project_params.keys().cloned().chain(tpl.params.iter().map(|(k, _)| k.clone()));
    for name in extra {
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// Adds a default parameter `name` to the template (empty value). False when the name is empty, not a
/// plain name, or already there.
pub(super) fn add_parameter(tpl: &mut SheetTemplate, name: &str) -> bool {
    let name = name.trim();
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !plain || tpl.params.iter().any(|(k, _)| k == name) {
        return false;
    }
    tpl.params.push((name.to_string(), String::new()));
    true
}

/// Widest block of rows of the panel; narrower panels give it their width less the side margins.
const BLOCK_MAX_W: f32 = 300.0;
const BLOCK_PAD: f32 = 12.0;
/// Room kept below the sections for the Parameters block: its header, note, buttons and a table of at least
/// `PARAM_MIN_ROWS` rows (see `defaults_section`).
const PARAM_MIN_ROWS: usize = 5;
const PARAMS_RESERVE: f32 = 250.0;
const PARAMS_RESERVE_CLOSED: f32 = 34.0;

/// Lays `add` out as a block centred in the width of the panel (at most `BLOCK_MAX_W` wide).
fn centred<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let avail = ui.available_width();
    let w = (avail - 2.0 * BLOCK_PAD).clamp(0.0, BLOCK_MAX_W);
    // The horizontal layout puts its own spacing between the margin and the block.
    let pad = ((avail - w) / 2.0 - ui.spacing().item_spacing.x).max(0.0);
    ui.horizontal(|ui| {
        ui.add_space(pad);
        ui.vertical(|ui| {
            ui.set_width(w);
            add(ui)
        })
        .inner
    })
    .inner
}

/// The Properties panel. `do_apply` is set by Apply to sheets (the view acts on it). Four sections fold:
/// Sheet, Title Block, Selected element, Parameters. The first three scroll above; the Parameters section sits
/// at the bottom, its table filling the rest of the panel.
pub(super) fn properties(ui: &mut egui::Ui, id: u64, src: &TbSource, tpl: &mut SheetTemplate, view: &mut TplView, do_apply: &mut bool, mm: bool) {
    let reserve = if view.sections[3] { PARAMS_RESERVE } else { PARAMS_RESERVE_CLOSED };
    let top_h = (ui.available_height() - reserve).max(120.0);
    egui::ScrollArea::vertical()
        .id_salt(("tpl_props", id))
        .max_height(top_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui_kit::section(ui, "Sheet", &mut view.sections[0]);
            if view.sections[0] {
                centred(ui, |ui| sheet_section(ui, id, tpl, mm));
            }
            ui.add_space(6.0);
            ui_kit::section(ui, "Title Block", &mut view.sections[1]);
            if view.sections[1] {
                centred(ui, |ui| block_section(ui, id, tpl, mm));
            }
            ui.add_space(6.0);
            ui_kit::section(ui, "Selected Element", &mut view.sections[2]);
            if view.sections[2] {
                centred(ui, |ui| selected_section(ui, tpl, src, view));
            }
            if view.tool == Tool::Param {
                ui.add_space(6.0);
                centred(ui, |ui| parameter_section(ui, src, tpl, view));
            }
            ui.add_space(8.0);
            centred(ui, |ui| {
                if ui_kit::fit_button(ui, "Apply to sheets", PROP_GROUP)
                    .on_hover_text("Paper, frame and missing default parameters go to every schematic sheet. This template becomes the project's.")
                    .clicked()
                {
                    *do_apply = true;
                }
                if let Some(m) = &view.msg {
                    ui.label(m.as_str());
                }
            });
        });
    ui.add_space(6.0);
    ui_kit::section(ui, "Parameters", &mut view.sections[3]);
    if view.sections[3] {
        // The bottom edge of the panel: the table ends there (a centred block reports less height inside).
        let bottom = ui.max_rect().bottom();
        centred(ui, |ui| defaults_section(ui, id, tpl, view, bottom));
    }
}

/// Paper, frame (one row of choices), margin and zones.
fn sheet_section(ui: &mut egui::Ui, id: u64, tpl: &mut SheetTemplate, mm: bool) {
    prop_row(ui, "Paper", |ui| {
        crate::ui_kit::combo(ui, ("tpl_paper", id), tpl.paper.clone(), crate::ui_kit::ComboW::Medium, |ui| {
            for (n, _, _) in PAPER_SIZES {
                ui.selectable_value(&mut tpl.paper, n.to_string(), n);
            }
        });
    });
    let cur = tpl.frame_style();
    prop_row(ui, "Frame", |ui| {
        let mut style = cur;
        crate::ui_kit::combo(ui, ("tpl_frame", id), cur.label(), crate::ui_kit::ComboW::Medium, |ui| {
            for s in FrameStyle::ALL {
                ui.selectable_value(&mut style, s, s.label());
            }
        });
        if style != cur {
            tpl.frame = Some(style);
            tpl.show_zones = style == FrameStyle::Zones;
        }
    });
    let style = tpl.frame_style();
    // Lengths of the schematics are shown in mm or inches (the app's setting), never in U.
    let lu = crate::sheet::LenUnit::of(mm);
    prop_row(ui, "Margin", |ui| {
        let mut custom = tpl.margin.is_some();
        if ui.checkbox(&mut custom, "").changed() {
            tpl.margin = custom.then_some(if style == FrameStyle::Zones { 32.0 } else { 16.0 });
        }
        match tpl.margin.as_mut() {
            Some(m) => {
                let mut shown = lu.tpl_to_shown(*m);
                let r = ui.add(
                    DragValue::new(&mut shown)
                        .range(lu.tpl_to_shown(16.0)..=lu.tpl_to_shown(200.0))
                        .speed(lu.tpl_speed())
                        .max_decimals(3)
                        .suffix(lu.suffix()),
                );
                if r.changed() {
                    *m = lu.tpl_from_shown(shown);
                }
                r
            }
            None => ui.weak("default"),
        };
    });
    let zones = style == FrameStyle::Zones;
    prop_row(ui, "Zone columns", |ui| ui.add_enabled(zones, DragValue::new(&mut tpl.zones_h).range(1..=26)));
    prop_row(ui, "Zone rows", |ui| ui.add_enabled(zones, DragValue::new(&mut tpl.zones_v).range(1..=26)));
    prop_row(ui, "1 U =", |ui| ui_kit::unit_size_row(ui, lu, &mut tpl.unit_mm));
    ui.weak("The grid, the coordinates and the content of the schematics count in U (100 mil = 2.54 mm by default).");
    prop_row(ui, "Snap distance", |ui| {
        let mut shown = lu.to_shown(tpl.snap_distance, tpl.unit_mm);
        if ui
            .add(
                DragValue::new(&mut shown)
                    .range(0.0..=1000.0)
                    .speed(lu.speed(tpl.unit_mm))
                    .max_decimals(3)
                    .suffix(lu.suffix()),
            )
            .changed()
        {
            tpl.snap_distance = lu.to_sub(shown, tpl.unit_mm);
        }
    });
    prop_row(ui, "Border colour", |ui| {
        let mut custom = tpl.border_color.is_some();
        if ui.checkbox(&mut custom, "").changed() {
            tpl.border_color = custom.then_some(crate::model::page::DEFAULT_BORDER);
        }
        match tpl.border_color.as_mut() {
            Some(c) => {
                ui_kit::colour_pick_rgb(ui, c);
            }
            None => {
                ui.weak("default (dark grey)");
            }
        }
    });
    prop_row(ui, "Font", |ui| {
        let label = if tpl.font.eq_ignore_ascii_case("mono") { "Mono" } else { "Default" };
        crate::ui_kit::combo(ui, ("tpl_font", id), label, crate::ui_kit::ComboW::Medium, |ui| {
            ui.selectable_value(&mut tpl.font, String::new(), "Default");
            ui.selectable_value(&mut tpl.font, "Mono".to_string(), "Mono");
        });
    });
    ui.weak("The schematic's texts use this font unless they name their own. The snap distance is how close the cursor must come to a pin or wire end to snap onto it.");
    ui.add_space(4.0);
    ui.label("Grid origin");
    ui.horizontal(|ui| ui_kit::origin_grid(ui, &mut tpl.grid_origin));
    ui.weak("Where the grid of the schematic starts on the sheet: its lines and snap pass through this point.");
}

/// Block size, the corner of the sheet it sits in, and the corner its coordinates count from.
fn block_section(ui: &mut egui::Ui, id: u64, tpl: &mut SheetTemplate, mm: bool) {
    // The block's size is shown in the schematic's unit (mm or in) and stored in the template's units.
    let lu = crate::sheet::LenUnit::of(mm);
    for (i, label) in ["Width", "Height"].into_iter().enumerate() {
        prop_row(ui, label, |ui| {
            let mut shown = lu.tpl_to_shown(tpl.size[i]);
            let r = ui.add(
                DragValue::new(&mut shown)
                    .range(lu.tpl_to_shown(20.0)..=lu.tpl_to_shown(2000.0))
                    .speed(lu.tpl_speed())
                    .max_decimals(3)
                    .suffix(lu.suffix()),
            );
            if r.changed() {
                tpl.size[i] = lu.tpl_from_shown(shown);
            }
        });
    }
    ui.add_space(4.0);
    ui.label("Position on sheet");
    ui_kit::corner_grid(ui, ("tpl_sheet_corner", id), &mut tpl.sheet_corner);
    ui.add_space(4.0);
    ui.label("Coordinates origin");
    let mut origin = tpl.origin();
    if ui_kit::corner_grid(ui, ("tpl_origin", id), &mut origin) {
        tpl.set_origin(origin);
    }
    ui.weak("Moves the origin only: the elements keep their place.");
}

/// The elements selected in the canvas. One element: its numbers and text. Several: the group's summary, its
/// X and Y, and the properties they share (see `multi_section`). Delete removes them all.
fn selected_section(ui: &mut egui::Ui, tpl: &mut SheetTemplate, src: &TbSource, view: &mut TplView) {
    if view.sels.len() > 1 {
        multi_section(ui, tpl, src, view);
        return;
    }
    let Some(&sel) = view.sels.first() else {
        ui.weak("Click an element to edit it. Shift+click or a rubber band selects several; drag moves them (on the grid); Delete removes them.");
        return;
    };
    let mut delete = false;
    match sel {
        Sel::Line(i) => {
            let Some(l) = tpl.lines.get_mut(i) else { return };
            point_row(ui, "A", &mut l.a);
            point_row(ui, "B", &mut l.b);
            width_row(ui, &mut l.width);
        }
        Sel::Arc(i) => {
            let Some(a) = tpl.arcs.get_mut(i) else { return };
            point_row(ui, "Centre", &mut a.center);
            prop_row(ui, "Radius", |ui| ui.add(DragValue::new(&mut a.r).speed(0.2).range(0.1..=2000.0)));
            prop_row(ui, "Start angle", |ui| ui.add(DragValue::new(&mut a.start).speed(0.5).suffix("°")));
            prop_row(ui, "End angle", |ui| ui.add(DragValue::new(&mut a.end).speed(0.5).suffix("°")));
            width_row(ui, &mut a.width);
        }
        Sel::Curve(i) => {
            let Some(c) = tpl.curves.get_mut(i) else { return };
            for (k, name) in ["Start", "Control 1", "Control 2", "End"].iter().enumerate() {
                point_row(ui, name, &mut c.pts[k]);
            }
            width_row(ui, &mut c.width);
        }
        Sel::Rect(i) => {
            let Some(r) = tpl.rects.get_mut(i) else { return };
            point_row(ui, "Corner A", &mut r.a);
            point_row(ui, "Corner B", &mut r.b);
            width_row(ui, &mut r.width);
        }
        Sel::Circle(i) => {
            let Some(c) = tpl.circles.get_mut(i) else { return };
            point_row(ui, "Centre", &mut c.center);
            prop_row(ui, "Radius", |ui| ui.add(DragValue::new(&mut c.r).speed(0.2).range(0.1..=2000.0)));
            prop_row(ui, "Filled", |ui| ui.checkbox(&mut c.filled, ""));
            width_row(ui, &mut c.width);
        }
        Sel::Text(i) => {
            let Some(t) = tpl.texts.get_mut(i) else { return };
            prop_row(ui, "X", |ui| ui.add(DragValue::new(&mut t.x).speed(0.5)));
            prop_row(ui, "Y", |ui| ui.add(DragValue::new(&mut t.y).speed(0.5)));
            prop_row(ui, "Text", |ui| ui.add(TextEdit::singleline(&mut t.text).desired_width(170.0)));
            prop_row(ui, "Height", |ui| ui.add(DragValue::new(&mut t.size).speed(0.2).range(1.0..=80.0)));
            prop_row(ui, "Bold", |ui| ui.checkbox(&mut t.bold, ""));
            prop_row(ui, "Text origin", |ui| ui_kit::anchor_grid(ui, &mut t.align, &mut t.valign));
        }
        Sel::Image(i) => {
            let Some(im) = tpl.images.get_mut(i) else { return };
            prop_row(ui, "X", |ui| ui.add(DragValue::new(&mut im.x).speed(0.5)));
            prop_row(ui, "Y", |ui| ui.add(DragValue::new(&mut im.y).speed(0.5)));
            let before = (im.w, im.h);
            prop_row(ui, "Width", |ui| ui.add(DragValue::new(&mut im.w).speed(0.5).range(1.0..=2000.0)));
            if im.keep_aspect && im.px[0] > 0 && im.w != before.0 {
                im.h = im.w * im.px[1] as f32 / im.px[0] as f32;
            }
            prop_row(ui, "Height", |ui| ui.add(DragValue::new(&mut im.h).speed(0.5).range(1.0..=2000.0)));
            let keep = im.keep_aspect;
            prop_row(ui, "Keep aspect", |ui| ui.checkbox(&mut im.keep_aspect, ""));
            if keep != im.keep_aspect && im.keep_aspect && im.px[0] > 0 {
                im.h = im.w * im.px[1] as f32 / im.px[0] as f32;
            }
            ui.label(format!("File: {}", im.name));
            if canvas::too_big(im) {
                ui.colored_label(Color32::from_rgb(0xc0, 0x60, 0x00), "Over 2 MB: the workspace file grows with it.");
            }
            if ui_kit::fit_button(ui, "Replace file...", PROP_GROUP).clicked() {
                match canvas::pick_image() {
                    Ok(new) => {
                        im.name = new.name;
                        im.data = new.data;
                        im.px = new.px;
                        if im.keep_aspect && im.px[0] > 0 {
                            im.h = im.w * im.px[1] as f32 / im.px[0] as f32;
                        }
                    }
                    Err(e) => view.msg = Some(e),
                }
            }
        }
    }
    ui.add_space(4.0);
    if ui_kit::fit_button(ui, "Delete", PROP_GROUP).clicked() {
        delete = true;
    }
    if delete {
        canvas::remove(tpl, sel);
        view.sels.clear();
    }
}

/// Several elements selected. The summary, then X and Y of the group's bounding box (an edit moves the whole group
/// by the difference), then one row per property that every selected element has. A row shows the common value,
/// or "mixed" when they differ; an edit writes the value to all of them.
fn multi_section(ui: &mut egui::Ui, tpl: &mut SheetTemplate, src: &TbSource, view: &mut TplView) {
    let sels = view.sels.clone();
    ui.label(multi::summary(&sels));
    if let Some((lo, _)) = multi::bbox_of(src, multi::inner_of(&src.tpl), &sels) {
        let (mut x, mut y) = (lo[0], lo[1]);
        let mut moved = false;
        prop_row(ui, "X", |ui| moved |= ui.add(DragValue::new(&mut x).speed(0.5)).changed());
        prop_row(ui, "Y", |ui| moved |= ui.add(DragValue::new(&mut y).speed(0.5)).changed());
        if moved {
            multi::translate_all(tpl, &sels, [x - lo[0], y - lo[1]]);
        }
    }
    for (n, label, range, speed, suffix) in [
        (multi::Num::Radius, "Radius", (0.1, 2000.0), 0.2, ""),
        (multi::Num::StartAngle, "Start angle", (-360.0, 360.0), 0.5, "°"),
        (multi::Num::EndAngle, "End angle", (-360.0, 360.0), 0.5, "°"),
        (multi::Num::Height, "Height", (1.0, 80.0), 0.2, ""),
        (multi::Num::Width, "Thickness", (0.0, 5.0), 0.05, " units"),
    ] {
        shared_num_row(ui, tpl, &sels, n, label, range, speed, suffix);
    }
    for (f, label) in [
        (multi::Flag::Filled, "Filled"),
        (multi::Flag::Bold, "Bold"),
        (multi::Flag::KeepAspect, "Keep aspect"),
    ] {
        shared_flag_row(ui, tpl, &sels, f, label);
    }
    if !matches!(multi::shared_by(&sels, |s| multi::anchor_of(tpl, s)), multi::Shared::Missing) {
        shared_anchor_row(ui, tpl, &sels);
    }
    ui.add_space(4.0);
    if ui_kit::fit_button(ui, "Delete", PROP_GROUP).clicked() {
        multi::remove_all(tpl, &sels);
        view.sels.clear();
    }
}

/// A number row for the selection: the common value, or "mixed"; rows that some element lacks do not show.
#[allow(clippy::too_many_arguments)]
fn shared_num_row(ui: &mut egui::Ui, tpl: &mut SheetTemplate, sels: &[Sel], n: multi::Num, label: &str, range: (f32, f32), speed: f64, suffix: &str) {
    let (v0, mixed) = match multi::shared_by(sels, |s| multi::num_of(tpl, s, n)) {
        multi::Shared::Missing => return,
        multi::Shared::Same(v) => (v, false),
        multi::Shared::Mixed(v) => (v, true),
    };
    let mut v = v0;
    let mut changed = false;
    prop_row(ui, label, |ui| {
        let mut dv = DragValue::new(&mut v).speed(speed).range(range.0..=range.1);
        if !suffix.is_empty() {
            dv = dv.suffix(suffix);
        }
        if mixed {
            dv = dv.custom_formatter(|_, _| "mixed".to_string());
        }
        changed = ui.add(dv).changed();
    });
    if changed {
        multi::set_num_all(tpl, sels, n, v);
    }
}

/// A yes-or-no row for the selection: the common state; a mixed state is marked and the click sets all.
fn shared_flag_row(ui: &mut egui::Ui, tpl: &mut SheetTemplate, sels: &[Sel], f: multi::Flag, label: &str) {
    let (v0, mixed) = match multi::shared_by(sels, |s| multi::flag_of(tpl, s, f)) {
        multi::Shared::Missing => return,
        multi::Shared::Same(v) => (v, false),
        multi::Shared::Mixed(v) => (v, true),
    };
    let mut v = v0;
    let mut changed = false;
    prop_row(ui, label, |ui| {
        changed = ui.checkbox(&mut v, "").changed();
        if mixed {
            ui.weak("mixed");
        }
    });
    if changed {
        multi::set_flag_all(tpl, sels, f, v);
    }
}

/// The text origin row for the selected texts: the common anchor, or "mixed" (the grid's choice sets all).
fn shared_anchor_row(ui: &mut egui::Ui, tpl: &mut SheetTemplate, sels: &[Sel]) {
    let (v0, mixed) = match multi::shared_by(sels, |s| multi::anchor_of(tpl, s)) {
        multi::Shared::Missing => return,
        multi::Shared::Same(v) => (v, false),
        multi::Shared::Mixed(v) => (v, true),
    };
    let (mut align, mut valign) = v0;
    let mut changed = false;
    prop_row(ui, "Text origin", |ui| {
        changed = ui_kit::anchor_grid(ui, &mut align, &mut valign);
        if mixed {
            ui.weak("mixed");
        }
    });
    if changed {
        multi::set_anchor_all(tpl, sels, align, valign);
    }
}

/// A row with the x and y of one point (template units).
fn point_row(ui: &mut egui::Ui, label: &str, p: &mut [f32; 2]) {
    prop_row(ui, label, |ui| {
        ui.add(DragValue::new(&mut p[0]).speed(0.5).prefix("x "));
        ui.add(DragValue::new(&mut p[1]).speed(0.5).prefix("y "));
    });
}

/// The thickness of a line (sheet units; 0 = the thin line).
fn width_row(ui: &mut egui::Ui, w: &mut f32) {
    prop_row(ui, "Thickness", |ui| ui.add(DragValue::new(w).speed(0.05).range(0.0..=5.0).suffix(" units")));
}

/// The Parameter tool's list: the parameters to place as `=Name` (the chip picks it, the next click on the sheet
/// places it), and a new name added to the template.
fn parameter_section(ui: &mut egui::Ui, src: &TbSource, tpl: &mut SheetTemplate, view: &mut TplView) {
    ui.weak("Pick a parameter, then click the sheet.");
    let names = parameter_names(src, tpl);
    let items: Vec<(&str, bool)> = names.iter().map(|n| (n.as_str(), *n == view.pick_param)).collect();
    if let Some(i) = ui_kit::chip_grid(ui, &items) {
        view.pick_param = names[i].clone();
    }
    ui.horizontal(|ui| {
        ui.add(TextEdit::singleline(&mut view.new_param).desired_width(130.0).hint_text("new name"));
        if ui_kit::fit_button(ui, "Add to template", PROP_GROUP).clicked() {
            if add_parameter(tpl, &view.new_param) {
                view.pick_param = view.new_param.trim().to_string();
                view.new_param.clear();
            } else {
                view.msg = Some("Use a plain name (letters, digits, _), not used yet.".into());
            }
        }
    });
}

/// The template's default parameters (for new sheets): the buttons above a table that fills the rest of the
/// panel (at least `PARAM_MIN_ROWS` rows, empty striped rows when there are fewer). Delete removes the
/// selected row.
fn defaults_section(ui: &mut egui::Ui, id: u64, tpl: &mut SheetTemplate, view: &mut TplView, bottom: f32) {
    ui.weak("Defaults for new sheets");
    let w = ui.available_width();
    let bw = ((w - 6.0) / 2.0).max(40.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if ui_kit::bordered_button(ui, "+ Parameter", bw).clicked() {
            tpl.params.push((format!("Param{}", tpl.params.len() + 1), String::new()));
        }
        if ui_kit::bordered_button_enabled(ui, view.param_sel.is_some(), "Delete", bw).clicked() {
            if let Some(i) = view.param_sel.take().filter(|&i| i < tpl.params.len()) {
                tpl.params.remove(i);
            }
        }
    });
    ui.add_space(4.0);
    // The table takes what is left, at least `PARAM_MIN_ROWS` rows (the header and the frame included).
    let min_h = TABLE_ROW_H + 6.0 + PARAM_MIN_ROWS as f32 * TABLE_ROW_H + 8.0;
    let h = (bottom - ui.cursor().top() - 8.0).max(min_h);
    let id = format!("tpl_params_{id}");
    let defs = [ColumnDef::new("name", "Name", true, 110.0), ColumnDef::new("value", "Value", true, 150.0)];
    // The arrangement is shared by every one of these tables (one saved entry).
    let mut saved = SavedColumns::load(ui.ctx(), "tpl_params", &defs);
    let ids = saved.set.visible_ids(&defs);
    let order = ListOrder::new(ui.ctx(), &id, &ids, tpl.params.len(), &["name", "value"], |i, k| {
        let (key, val) = &tpl.params[i];
        SortVal::Text(if k == "name" { key.clone() } else { val.clone() })
    });
    let mut sel = order.display(view.param_sel);
    let mut clicked: Option<usize> = None;
    let table = order.apply(Table::new(&id, &[]).height(h).columns(&mut saved.set, &defs), &mut clicked);
    table.show(
        ui,
        tpl.params.len(),
        &mut sel,
        &mut |ui, shown, k, rect, _| {
            let (key, val) = &mut tpl.params[order.data(shown)];
            let mut cu = cell_ui(ui, rect);
            let w = cu.available_width() - 4.0;
            let field = if ids[k] == "name" { key } else { val };
            cu.add(TextEdit::singleline(field).desired_width(w));
        },
        &mut |_, _| {},
    );
    order.finish(ui.ctx(), &id, clicked);
    saved.end(ui);
    view.param_sel = sel.map(|s| order.data(s));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SheetTemplate;
    use crate::sheet::title_block::TbValues;
    use std::collections::BTreeMap;

    #[test]
    fn a_parameter_is_added_from_the_list_once() {
        let mut t = SheetTemplate::default();
        let mut project = BTreeMap::new();
        project.insert("tcaas".to_string(), "trt".to_string());
        let src = TbSource::new(
            t.clone(),
            BTreeMap::new(),
            TbValues {
                project_params: project,
                ..TbValues::default()
            },
        );
        let names = parameter_names(&src, &t);
        assert!(
            names.contains(&"Title".to_string()) && names.contains(&"tcaas".to_string()),
            "specials and project parameters"
        );
        assert!(names.contains(&"DrawnBy".to_string()), "the template's own defaults");
        assert_eq!(names.iter().filter(|n| *n == "Title").count(), 1, "no repeats");
        // Adding a new name from the panel: once, plain names only.
        assert!(add_parameter(&mut t, "Approved"));
        assert!(!add_parameter(&mut t, "Approved"), "already there");
        assert!(!add_parameter(&mut t, "Bad Name!"), "not a plain name");
        assert!(!add_parameter(&mut t, "  "), "empty");
        assert_eq!(t.params.last().map(|p| p.0.as_str()), Some("Approved"));
    }
}
