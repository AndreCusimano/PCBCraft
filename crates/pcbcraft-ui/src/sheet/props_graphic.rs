//! Properties of the schematic graphics: one form for every shape (line, rectangle, polygon, ellipse, circle, arc,
//! elliptical arc, round rectangle, Bezier). The rows that do not apply to a shape are left out. A picture keeps
//! its own rows (see `obj_props`). Sections: Location (position, size, radii, angles, Locked), Properties (line,
//! fill), Vertices (a table of the points of a line, polygon or Bezier).

use super::obj_props::{loc_row, locked_row, num, num_off, opt_colour, own_colour};
use crate::model::*;
use crate::ui_kit;
use crate::ui_kit::table::{Col, Table};
use eframe::egui::{self, Pos2, Ui};

/// The preset a line width is, if it is one of the fixed widths (Smallest / Small / Medium / Large).
pub fn width_preset(width: f32) -> Option<LineWidth> {
    LineWidth::ALL.into_iter().find(|w| (w.factor() - width).abs() < 1e-3)
}

/// Memory key of the Line Width combo's "Custom…" choice, which shows the width as a number.
fn custom_width_id() -> egui::Id {
    egui::Id::new("sch_draw_width_custom")
}

/// The width, own colour and extra settings of a shape, and its Filled flag when the kind has one. None for
/// a picture.
type StyleFields<'a> = (&'a mut f32, &'a mut Option<[u8; 3]>, &'a mut DrawExt, Option<&'a mut bool>);

fn style_fields(d: &mut SchDrawing) -> Option<StyleFields<'_>> {
    match d {
        SchDrawing::Line { width, color, ext, .. }
        | SchDrawing::Arc { width, color, ext, .. }
        | SchDrawing::EllArc { width, color, ext, .. }
        | SchDrawing::Bezier { width, color, ext, .. } => Some((width, color, ext, None)),
        SchDrawing::Rect { width, color, ext, filled, .. }
        | SchDrawing::Polygon { width, color, ext, filled, .. }
        | SchDrawing::Ellipse { width, color, ext, filled, .. }
        | SchDrawing::Circle { width, color, ext, filled, .. }
        | SchDrawing::RoundRect { width, color, ext, filled, .. } => Some((width, color, ext, Some(filled))),
        SchDrawing::Image { .. } => None,
    }
}

/// A width and height row. Returns true when it changed.
fn size_row(ui: &mut Ui, size: &mut [f32; 2], mm: bool, um: f32) -> bool {
    let mut changed = false;
    ui_kit::prop_row(ui, "Size (W/H)", |ui| {
        changed |= num(ui, &mut size[0], mm, um);
        changed |= num(ui, &mut size[1], mm, um);
    });
    changed
}

/// An angle row in degrees. Returns true when it changed.
fn angle_row(ui: &mut Ui, label: &str, deg: &mut f32) -> bool {
    let mut changed = false;
    ui_kit::prop_row(ui, label, |ui| changed |= ui.add(egui::DragValue::new(deg).suffix("\u{b0}")).changed());
    changed
}

/// The Line Width row: the four fixed widths, or "Custom…" which shows the width as a number. Returns true when it
/// changed.
fn line_width_row(ui: &mut Ui, width: &mut f32, mm: bool, um: f32) -> bool {
    let mut changed = false;
    let ctx = ui.ctx().clone();
    let preset = width_preset(*width);
    let custom = preset.is_none() || ctx.data(|d| d.get_temp::<bool>(custom_width_id()).unwrap_or(false));
    let shown = if custom {
        "Custom\u{2026}".to_string()
    } else {
        preset.map(|w| w.name().to_string()).unwrap_or_default()
    };
    ui_kit::prop_row(ui, "Line Width", |ui| {
        ui_kit::combo(ui, "draw_line_width", shown, ui_kit::ComboW::Medium, |ui| {
            for w in LineWidth::ALL {
                if ui.selectable_label(!custom && preset == Some(w), w.name()).clicked() {
                    *width = w.factor();
                    changed = true;
                    ctx.data_mut(|d| d.insert_temp(custom_width_id(), false));
                }
            }
            if ui.selectable_label(custom, "Custom\u{2026}").clicked() {
                ctx.data_mut(|d| d.insert_temp(custom_width_id(), true));
            }
        });
    });
    if custom {
        ui_kit::prop_row(ui, "Width", |ui| changed |= num(ui, width, mm, um));
    }
    changed
}

/// The Line Style row: Solid, Dashed or Dotted. Returns true when it changed.
fn line_style_row(ui: &mut Ui, style: &mut LineStyle) -> bool {
    let mut changed = false;
    ui_kit::prop_row(ui, "Line Style", |ui| {
        ui_kit::combo(ui, "draw_line_style", style.name(), ui_kit::ComboW::Medium, |ui| {
            for s in LineStyle::ALL {
                changed |= ui.selectable_value(style, s, s.name()).changed();
            }
        });
    });
    changed
}

/// The vertex table of a line, polygon or Bezier: # (not editable), and X and Y as editable numbers in the cells.
/// Returns true when a point changed.
fn vertex_table(ui: &mut Ui, id: &str, points: &mut [[f32; 2]], mm: bool, um: f32, go: Pos2) -> bool {
    let mut changed = false;
    let cols = [Col::fixed("#", 36.0), Col::sized("X", 90.0), Col::sized("Y", 90.0)];
    let rows = points.len();
    let mut sel: Option<usize> = None;
    ui_kit::in_form(ui, |ui| {
        // The whole height: the header and every row (the body is capped by its height otherwise).
        let height = crate::ui_kit::table::TABLE_ROW_H * (rows as f32 + 1.0) + 6.0;
        Table::new(id, &cols).height(height).not_selectable().show(
            ui,
            rows,
            &mut sel,
            &mut |ui, n, k, rect, _on| match k {
                0 => {
                    let text = (n + 1).to_string();
                    crate::ui_kit::table::clipped_cell(ui, rect, &text, ui_kit::pal::TEXT);
                }
                1 | 2 => {
                    let mut cell = crate::ui_kit::table::cell_ui(ui, rect);
                    let off = if k == 1 { go.x } else { go.y };
                    changed |= num_off(&mut cell, &mut points[n][k - 1], mm, um, off);
                }
                _ => {}
            },
            &mut |_, _| {},
        );
    });
    changed
}

/// The Properties form of a shape: its sections. Returns true when the shape changed.
pub(super) fn form(ui: &mut Ui, d: &mut SchDrawing, mm: bool, um: f32, go: Pos2) -> bool {
    let mut changed = false;
    if matches!(d, SchDrawing::Image { .. }) {
        return false;
    }
    let title = kind_name(d);
    if ui_kit::section_mem(ui, &format!("{title} \u{203a} Location"), "Location") {
        // The first point of a line, polygon or Bezier; the corner of a box; the centre of a round shape.
        match d {
            SchDrawing::Line { points, .. } | SchDrawing::Polygon { points, .. } | SchDrawing::Bezier { points, .. } => {
                if let Some(p0) = points.first_mut() {
                    changed |= loc_row(ui, p0, mm, um, go);
                }
            }
            SchDrawing::Rect { min, max, .. } | SchDrawing::RoundRect { min, max, .. } => {
                changed |= loc_row(ui, min, mm, um, go);
                let mut size = [max[0] - min[0], max[1] - min[1]];
                if size_row(ui, &mut size, mm, um) {
                    *max = [min[0] + size[0].max(0.0), min[1] + size[1].max(0.0)];
                    changed = true;
                }
            }
            SchDrawing::Ellipse { c, r, .. } => {
                changed |= loc_row(ui, c, mm, um, go);
                let mut size = [r[0] * 2.0, r[1] * 2.0];
                if size_row(ui, &mut size, mm, um) {
                    *r = [(size[0] * 0.5).max(0.0), (size[1] * 0.5).max(0.0)];
                    changed = true;
                }
            }
            SchDrawing::Circle { c, r, .. } => {
                changed |= loc_row(ui, c, mm, um, go);
                ui_kit::prop_row(ui, "Radius", |ui| changed |= num(ui, r, mm, um));
            }
            SchDrawing::Arc { c, r, start_deg, end_deg, .. } => {
                changed |= loc_row(ui, c, mm, um, go);
                ui_kit::prop_row(ui, "Radius", |ui| changed |= num(ui, r, mm, um));
                changed |= angle_row(ui, "Start", start_deg);
                changed |= angle_row(ui, "End", end_deg);
            }
            SchDrawing::EllArc { c, r, start_deg, end_deg, .. } => {
                changed |= loc_row(ui, c, mm, um, go);
                ui_kit::prop_row(ui, "X radius", |ui| changed |= num(ui, &mut r[0], mm, um));
                ui_kit::prop_row(ui, "Y radius", |ui| changed |= num(ui, &mut r[1], mm, um));
                changed |= angle_row(ui, "Start", start_deg);
                changed |= angle_row(ui, "End", end_deg);
            }
            SchDrawing::Image { .. } => {}
        }
        // A rectangle's corner radius: one value while both radii agree (the Rectangle command's own), X and Y when
        // an older round rectangle has two. Above 0 the rectangle is round, at 0 square again (`set_corner_radius`).
        if let Some((mut rx, mut ry)) = super::obj_graphic::corner_radius(d) {
            let mut edited = false;
            if (rx - ry).abs() < 1e-6 {
                ui_kit::prop_row(ui, "Corner radius", |ui| edited |= num(ui, &mut rx, mm, um));
                ry = rx;
            } else {
                ui_kit::prop_row(ui, "Corner radius X", |ui| edited |= num(ui, &mut rx, mm, um));
                ui_kit::prop_row(ui, "Corner radius Y", |ui| edited |= num(ui, &mut ry, mm, um));
            }
            if edited {
                changed |= super::obj_graphic::set_corner_radius(d, rx, ry);
            }
        }
        if let Some((_, _, ext, _)) = style_fields(d) {
            changed |= locked_row(ui, &mut ext.locked);
        }
    }
    if ui_kit::section_mem(ui, &format!("{title} \u{203a} Properties"), "Properties") {
        if let Some((width, color, ext, filled)) = style_fields(d) {
            changed |= line_width_row(ui, width, mm, um);
            changed |= line_style_row(ui, &mut ext.line_style);
            changed |= own_colour(ui, color);
            if let Some(filled) = filled {
                ui_kit::prop_row(ui, "Filled", |ui| changed |= ui.checkbox(filled, "").changed());
                if *filled {
                    changed |= opt_colour(ui, "Fill Colour", &mut ext.fill_color, [0xff, 0xff, 0xff]);
                    ui_kit::prop_row(ui, "Transparent", |ui| changed |= ui.checkbox(&mut ext.transparent, "").changed());
                }
            }
        }
    }
    if let SchDrawing::Line { points, .. } | SchDrawing::Polygon { points, .. } | SchDrawing::Bezier { points, .. } = d {
        if ui_kit::section_mem(ui, &format!("{title} \u{203a} Vertices"), "Vertices") {
            changed |= vertex_table(ui, "sch_graphic_vertices", points, mm, um, go);
        }
    }
    changed
}

/// The kind name of a shape, for the Properties title.
pub fn kind_name(d: &SchDrawing) -> &'static str {
    match d {
        SchDrawing::Line { .. } => "Line",
        SchDrawing::Rect { .. } => "Rectangle",
        SchDrawing::Polygon { .. } => "Polygon",
        SchDrawing::Ellipse { .. } => "Ellipse",
        SchDrawing::Arc { .. } => "Arc",
        SchDrawing::Circle { .. } => "Full Circle",
        SchDrawing::EllArc { .. } => "Elliptical Arc",
        // One Rectangle command: a round rectangle is a rectangle with a corner radius (the Properties sections keep
        // their state when the radius goes to 0 and back).
        SchDrawing::RoundRect { .. } => "Rectangle",
        SchDrawing::Bezier { .. } => "Bezier",
        SchDrawing::Image { .. } => "Graphic",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixed_widths_are_presets_and_others_are_custom() {
        assert_eq!(width_preset(1.0), Some(LineWidth::Small));
        assert_eq!(width_preset(0.5), Some(LineWidth::Smallest));
        assert_eq!(width_preset(2.0), Some(LineWidth::Medium));
        assert_eq!(width_preset(3.0), Some(LineWidth::Large));
        assert_eq!(width_preset(1.7), None);
    }

    #[test]
    fn every_kind_has_a_name() {
        let line = SchDrawing::Line {
            points: vec![[0.0, 0.0], [1.0, 0.0]],
            width: 1.0,
            color: None,
            ext: DrawExt::default(),
        };
        assert_eq!(kind_name(&line), "Line");
        let rr = SchDrawing::RoundRect {
            min: [0.0, 0.0],
            max: [4.0, 4.0],
            rx: 1.0,
            ry: 1.0,
            filled: false,
            width: 1.0,
            color: None,
            ext: DrawExt::default(),
        };
        assert_eq!(kind_name(&rr), "Rectangle", "the round rectangle is the rectangle with a radius");
    }
}
