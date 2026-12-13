//! Stackup band of the Layer Stack Manager (reference 100015): one row per stack row, painted by row type
//! (overlay and solder mask green, signal copper orange-brown, prepreg light grey-brown, core darker). The
//! columns have a header with draggable separators (`ui_kit::table`). Right-click a row for the menu:
//! insert above or below, delete, move up or down.
#![allow(unused_variables, clippy::ptr_arg)]

use super::view_stackup::{add_layer, len_drag, move_row, StackView};
use crate::board::stackup_ops::{self, RowEdit};
use crate::model::materials::{MaterialClass, MaterialLibrary};
use crate::model::{NetId, StackKind, StackLayer, Stackup};
use crate::ui_kit::pal;
use crate::ui_kit::table::{header_row, load_widths};
use eframe::egui::{self, pos2, vec2, Align, Color32, DragValue, Layout, Rect, Sense, Shape, Stroke, StrokeKind, UiBuilder};

/// First width (px) of every column but "#": all the same, they stay resizable.
pub(super) const COL_W: f32 = 104.0;
/// Widths (px) of the layer table: #, Name, Type, Material, Weight, Thickness, Dk, Df, Plane, Plane net.
pub(super) const LAYER_COLS: [f32; 10] = [30.0, COL_W, COL_W, COL_W, COL_W, COL_W, COL_W, COL_W, COL_W, COL_W];
/// Height of a table row (px).
pub(super) const ROW_H: f32 = crate::ui_kit::table::ROW_H;
/// Columns of the layer table shared with the other bands: "#" and "Name".
pub(super) const LEAD: usize = 2;
/// Where the layer table keeps its widths, and the shared "#"/"Name" ones.
pub(super) fn cols_key() -> &'static str {
    "stackup_cols_layers"
}
pub(super) fn lead_key() -> egui::Id {
    egui::Id::new("stackup_cols_lead")
}

const OVERLAY_ROW: Color32 = Color32::from_rgb(0x2b, 0x6b, 0x3c);
const COPPER_ROW: Color32 = Color32::from_rgb(0xc0, 0x74, 0x42);
const PREPREG_ROW: Color32 = Color32::from_rgb(0x84, 0x7b, 0x69);
const CORE_ROW: Color32 = Color32::from_rgb(0x5a, 0x52, 0x45);
const OTHER_ROW: Color32 = Color32::from_rgb(0x4a, 0x4a, 0x4a);

/// Fill of a stack row by its type. The colours follow the reference's groups; the values are ours.
pub(super) fn row_fill(row: &StackLayer) -> Color32 {
    match row.kind {
        StackKind::Overlay | StackKind::SolderMask => OVERLAY_ROW,
        StackKind::Copper => COPPER_ROW,
        StackKind::Dielectric if row.dielectric_type == "Core" => CORE_ROW,
        StackKind::Dielectric => PREPREG_ROW,
        StackKind::Paste => OTHER_ROW,
    }
}

/// The Type shown for a row that is not a dielectric (a dielectric has its Core / Prepreg combo).
fn type_label(row: &StackLayer) -> &'static str {
    match row.kind {
        StackKind::Copper => "Signal",
        StackKind::SolderMask => "Solder Mask",
        StackKind::Overlay => "Overlay",
        StackKind::Paste => "Paste",
        StackKind::Dielectric => "Dielectric",
    }
}

/// Copper weight of a copper row in ounces, from its thickness (reconstructed: 1 oz of foil is 35 um,
/// the usual convention; the reference shows the same "1oz" entries).
fn weight_label(row: &StackLayer) -> String {
    if row.kind != StackKind::Copper {
        return String::new();
    }
    let oz = row.thickness.mm64() / 0.035;
    if (oz - oz.round()).abs() < 0.05 {
        format!("{}oz", oz.round())
    } else {
        format!("{oz:.2}oz")
    }
}

/// Classes of library material each kind of row takes (copper foil, cores and prepregs, masks).
fn material_classes(kind: StackKind) -> &'static [MaterialClass] {
    match kind {
        StackKind::Copper => &[MaterialClass::Copper],
        StackKind::Dielectric => &[MaterialClass::Core, MaterialClass::Prepreg],
        StackKind::SolderMask => &[MaterialClass::SolderMask],
        _ => &[],
    }
}

/// One table row, drawn at `origin` with the column `widths`. The background is painted first (fill by
/// row type, selection outline on top); `cell(ui, column)` draws each column in its own child ui of exactly
/// that size. The row's click response is registered before the cells, so cells that take input (combos,
/// checkboxes) keep their own clicks. The cursor of `ui` moves below the row.
pub(super) fn table_row(
    ui: &mut egui::Ui,
    id: egui::Id,
    origin: egui::Pos2,
    widths: &[f32],
    fill: Color32,
    selected: bool,
    mut cell: impl FnMut(&mut egui::Ui, usize),
) -> egui::Response {
    let total: f32 = widths.iter().sum();
    let rect = Rect::from_min_size(origin, vec2(total, ROW_H));
    let bg = ui.painter().add(Shape::Noop);
    let resp = ui.interact(rect, id, Sense::click());
    let mut x = origin.x;
    for (c, w) in widths.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x, origin.y), vec2(*w, ROW_H));
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(r.shrink2(vec2(2.0, 0.0)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_clip_rect(r.intersect(ui.clip_rect()));
        // input fields take the width of their column, so they line up down the column
        child.spacing_mut().interact_size.x = (*w - 8.0).max(20.0);
        cell(&mut child, c);
        x += w;
    }
    ui.painter().set(bg, Shape::rect_filled(rect, 0.0, fill));
    if selected {
        ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.5_f32, pal::ACCENT), StrokeKind::Inside);
    }
    ui.allocate_rect(rect, Sense::hover());
    resp
}

/// What the row menu asks for.
#[derive(Clone, Copy)]
enum RowMenu {
    Above,
    Below,
    Delete,
    Up,
    Down,
}

/// Stackup band: the layer table. Returns the result of the last operation (None when none ran).
pub(super) fn stackup_tab(
    ui: &mut egui::Ui,
    stack: &mut Stackup,
    st: &mut StackView,
    mm: bool,
    nets: &[(NetId, String)],
    lib: &MaterialLibrary,
) -> Option<Result<(), String>> {
    let mut op: Option<Result<(), String>> = None;
    let mut widths = load_widths(ui.ctx(), cols_key(), lead_key(), &LAYER_COLS, LEAD);
    let mut edits: Vec<(usize, RowEdit)> = vec![];
    let mut planes: Vec<(usize, bool)> = vec![];
    let mut plane_nets: Vec<(usize, NetId)> = vec![];
    let mut menu: Option<(usize, RowMenu)> = None;
    let mut sel = st.sel_row;

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let head: Vec<String> = ["#", "Name", "Type", "Material", "Weight", "Thickness", "Dk", "Df", "Plane", "Plane net"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        header_row(ui, cols_key(), lead_key(), &head, &mut widths, LEAD, None);

        let mut copper_no = 0usize;
        for i in 0..stack.layers.len() {
            let row = stack.layers[i].clone();
            let is_copper = row.kind == StackKind::Copper;
            if is_copper {
                copper_no += 1;
            }
            let origin = ui.cursor().min;
            let resp = table_row(
                ui,
                ui.id().with(("stack_row", i)),
                origin,
                &widths,
                row_fill(&row),
                st.sel_row == i,
                |ui, c| match c {
                    0 => {
                        if is_copper {
                            ui.label(copper_no.to_string());
                        }
                    }
                    1 => {
                        ui.label(row.name.as_str());
                    }
                    2 => {
                        if row.kind == StackKind::Dielectric {
                            let mut t = row.dielectric_type.clone();
                            let shown = if t.is_empty() { "Dielectric".to_string() } else { t.clone() };
                            crate::ui_kit::table::cell_combo(ui, ("dtype", i), shown, |ui| {
                                for opt in ["Core", "Prepreg"] {
                                    ui.selectable_value(&mut t, opt.to_string(), opt);
                                }
                            });
                            if t != row.dielectric_type {
                                edits.push((
                                    i,
                                    RowEdit {
                                        dielectric_type: Some(t),
                                        ..Default::default()
                                    },
                                ));
                            }
                        } else {
                            ui.label(type_label(&row));
                        }
                    }
                    3 => {
                        let classes = material_classes(row.kind);
                        if classes.is_empty() {
                            ui.label("-");
                        } else {
                            let mut m = row.material.clone();
                            crate::ui_kit::table::cell_combo(ui, ("mat", i), m.clone(), |ui| {
                                for c in classes {
                                    for mat in lib.of_class(*c) {
                                        ui.selectable_value(&mut m, mat.name.clone(), mat.name.as_str());
                                    }
                                }
                            });
                            if m != row.material {
                                let thickness_mm = lib.find(&m).filter(|_| is_copper).map(|x| x.thickness.mm64());
                                edits.push((
                                    i,
                                    RowEdit {
                                        material: Some(m),
                                        thickness_mm,
                                        ..Default::default()
                                    },
                                ));
                            }
                        }
                    }
                    4 => {
                        ui.label(weight_label(&row));
                    }
                    5 => {
                        if let Some(t) = len_drag(ui, row.thickness.mm64(), mm, 0.0, 100.0, 0.005) {
                            edits.push((
                                i,
                                RowEdit {
                                    thickness_mm: Some(t),
                                    ..Default::default()
                                },
                            ));
                        }
                    }
                    6 => {
                        if matches!(row.kind, StackKind::Dielectric | StackKind::SolderMask) {
                            let mut dk = row.dk;
                            if ui.add(DragValue::new(&mut dk).range(1.0..=20.0).speed(0.01).max_decimals(2)).changed() {
                                edits.push((
                                    i,
                                    RowEdit {
                                        dk: Some(dk),
                                        ..Default::default()
                                    },
                                ));
                            }
                        }
                    }
                    7 => {
                        if matches!(row.kind, StackKind::Dielectric | StackKind::SolderMask) {
                            let mut df = row.df;
                            if ui.add(DragValue::new(&mut df).range(0.0..=1.0).speed(0.0005).max_decimals(4)).changed() {
                                edits.push((
                                    i,
                                    RowEdit {
                                        df: Some(df),
                                        ..Default::default()
                                    },
                                ));
                            }
                        }
                    }
                    8 => {
                        if is_copper {
                            let mut p = row.plane;
                            if ui.checkbox(&mut p, "").changed() {
                                planes.push((i, p));
                            }
                        }
                    }
                    9 if is_copper && row.plane => {
                        let mut n = row.plane_net;
                        let shown = nets
                            .iter()
                            .find(|x| x.0 == row.plane_net)
                            .map(|x| x.1.clone())
                            .unwrap_or_else(|| "(none)".into());
                        crate::ui_kit::table::cell_combo(ui, ("pnet", i), shown, |ui| {
                            ui.selectable_value(&mut n, NetId::default(), "(none)");
                            for (nid, name) in nets {
                                ui.selectable_value(&mut n, *nid, name.as_str());
                            }
                        });
                        if n != row.plane_net {
                            plane_nets.push((i, n));
                        }
                    }
                    _ => {}
                },
            );
            if resp.clicked() || resp.secondary_clicked() {
                sel = i;
            }
            resp.context_menu(|ui| {
                if ui.button("Insert layer above").clicked() {
                    menu = Some((i, RowMenu::Above));
                    ui.close_menu();
                }
                if ui.button("Insert layer below").clicked() {
                    menu = Some((i, RowMenu::Below));
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Delete").clicked() {
                    menu = Some((i, RowMenu::Delete));
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Move up").clicked() {
                    menu = Some((i, RowMenu::Up));
                    ui.close_menu();
                }
                if ui.button("Move down").clicked() {
                    menu = Some((i, RowMenu::Down));
                    ui.close_menu();
                }
            });
        }
    });

    st.sel_row = sel;
    if !edits.is_empty() {
        let mut result = Ok(());
        for (i, e) in &edits {
            if let Err(e) = stackup_ops::edit_row(stack, *i, e, lib) {
                result = Err(e);
            }
        }
        op = Some(result);
    }
    for (i, p) in planes {
        stack.layers[i].plane = p;
    }
    for (i, n) in plane_nets {
        stack.layers[i].plane_net = n;
    }
    if let Some((i, m)) = menu {
        st.sel_row = i;
        op = Some(match m {
            RowMenu::Above => add_layer(stack, i, true).map(|r| st.sel_row = r),
            RowMenu::Below => add_layer(stack, i, false).map(|r| st.sel_row = r),
            RowMenu::Delete => {
                if stack.remove(i) {
                    st.sel_row = i.min(stack.layers.len().saturating_sub(1));
                    Ok(())
                } else {
                    Err("This row cannot be deleted: a dielectric goes with its copper layer, Top and Bottom stay".into())
                }
            }
            RowMenu::Up => move_row(stack, i, true).map(|r| st.sel_row = r),
            RowMenu::Down => move_row(stack, i, false).map(|r| st.sel_row = r),
        });
    }
    if stack.layers.get(st.sel_row).is_none() {
        st.sel_row = 0;
    }
    op
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Layer;
    use crate::units::Nm;

    #[test]
    fn initial_columns_are_equal_but_the_first() {
        assert!(LAYER_COLS[0] < LAYER_COLS[1]);
        assert!(LAYER_COLS[1..].iter().all(|w| *w == LAYER_COLS[1]));
    }

    #[test]
    fn lengths_have_three_decimals_in_mm_and_two_in_mil() {
        use super::super::view_stackup::{decimals, fmt_len};
        assert_eq!(fmt_len(Nm::ZERO, true), "0.000 mm");
        assert_eq!(fmt_len(Nm::from_mm(1.6), true), "1.600 mm");
        assert_eq!((decimals(true), decimals(false)), (3, 2));
    }

    #[test]
    fn copper_weight_is_read_from_the_foil_thickness() {
        let mut row = StackLayer {
            name: "x".into(),
            kind: StackKind::Copper,
            thickness: Nm::from_mm(0.035),
            material: "Copper".into(),
            dk: 0.0,
            layer: Some(Layer::Top),
            df: 0.0,
            dielectric_type: String::new(),
            plane: false,
            plane_net: NetId::NONE,
        };
        assert_eq!(weight_label(&row), "1oz");
        row.thickness = Nm::from_mm(0.0175);
        assert_eq!(weight_label(&row), "0.50oz");
        row.kind = StackKind::Dielectric;
        assert_eq!(weight_label(&row), "");
    }

    #[test]
    fn rows_are_coloured_by_type() {
        let mk = |kind: StackKind, t: &str| StackLayer {
            name: "x".into(),
            kind,
            thickness: Nm::ZERO,
            material: String::new(),
            dk: 0.0,
            layer: None,
            df: 0.0,
            dielectric_type: t.into(),
            plane: false,
            plane_net: NetId::NONE,
        };
        assert_eq!(row_fill(&mk(StackKind::SolderMask, "")), OVERLAY_ROW);
        assert_eq!(row_fill(&mk(StackKind::Copper, "")), COPPER_ROW);
        assert_eq!(row_fill(&mk(StackKind::Dielectric, "Prepreg")), PREPREG_ROW);
        assert_eq!(row_fill(&mk(StackKind::Dielectric, "Core")), CORE_ROW);
    }
}
