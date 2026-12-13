//! Via Types band of the Layer Stack Manager (reference 100048): the stack rows on the left (#, Name, Type,
//! Thickness) and one column per via type on the right, named by its span ("Thru 1:6"). Each column draws
//! the barrel from its first copper layer to its last one, with a pad on every copper layer it reaches.
//! Clicking a column selects that via type (its settings are in Properties). The first one is always the
//! standard through-all via; "Add" adds a Top-to-Bottom through type, "Delete" removes the selected one. The via types are the stack's drill pairs.
#![allow(unused_variables, clippy::ptr_arg)]

use super::view_stackup::{fmt_len, StackView};
use super::view_stackup_table::{lead_key, row_fill, table_row, LEAD, ROW_H};
use crate::model::{DrillPair, Layer, StackKind, Stackup, ViaFill, ViaTemplate};
use crate::ui_kit::pal;
use crate::ui_kit::table::{header_row, load_widths};
use crate::units::Nm;
use eframe::egui::{self, pos2, vec2, Color32, Rect, Stroke, StrokeKind};

/// Widths (px) of the left table: #, Name, Type, Thickness.
const LEFT_COLS: [f32; 4] = [30.0, 104.0, 104.0, 104.0];
fn cols_key() -> &'static str {
    "stackup_cols_vias"
}
/// Width (px) of one via type column.
const VIA_COL_W: f32 = 104.0;
const BARREL: Color32 = Color32::from_rgb(0xd8, 0x96, 0x52);
const PAD: Color32 = Color32::from_rgb(0xe8, 0xb0, 0x70);

/// Name of a via type from its span: "Thru 1:6" for Top to Bottom, "Blind" when one end is an outer
/// layer, "Buried" when neither is, and "Laser" for a laser microvia. The numbers are the copper numbers
/// of the left table. Estimated: the rule for the other kinds.
pub(super) fn via_type_name(stack: &Stackup, p: &DrillPair) -> String {
    let cu = stack.copper_layers();
    let (Some(a), Some(b)) = (cu.iter().position(|l| *l == p.from), cu.iter().position(|l| *l == p.to)) else {
        return format!("{}-{}", p.from.name(), p.to.name());
    };
    let (lo, hi) = (a.min(b), a.max(b));
    let last = cu.len().saturating_sub(1);
    let outer = |i: usize| i == 0 || i == last;
    let kind = if p.laser {
        "Laser"
    } else if outer(lo) && outer(hi) {
        "Thru"
    } else if outer(lo) || outer(hi) {
        "Blind"
    } else {
        "Buried"
    };
    format!("{kind} {}:{}", lo + 1, hi + 1)
}

/// Rows of the stack a via type runs between: the indices of its first and last copper rows, in stack
/// order. None when one of its layers is not a copper row of the stack.
pub(super) fn span_rows(stack: &Stackup, p: &DrillPair) -> Option<(usize, usize)> {
    let row = |l: Layer| stack.layers.iter().position(|r| r.kind == StackKind::Copper && r.layer == Some(l));
    let (a, b) = (row(p.from)?, row(p.to)?);
    Some((a.min(b), a.max(b)))
}

/// The standard through-all via: first copper layer to last, whatever the number of layers. It is always the
/// first via type (a stored Top-Bottom pair is moved there, else one is added) and cannot be deleted.
pub(super) fn ensure_standard_via(stack: &mut Stackup) {
    crate::project::store_ops::ensure_standard_via(stack);
}

/// Buttons of the Via Types band: Add a through-type to edit, Delete the selected one (not the standard via).
pub(super) fn via_head(ui: &mut egui::Ui, stack: &mut Stackup, st: &mut StackView) {
    use crate::ui_kit::{bordered_button, bordered_button_enabled};
    let bw = super::view_stackup::fit_btn_width(ui, &["Add", "Delete"]);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if bordered_button(ui, "Add", bw).clicked() {
            let cu = stack.copper_layers();
            if let (Some(first), Some(last)) = (cu.first().copied(), cu.last().copied()) {
                stack.drill_pairs.push(DrillPair {
                    from: first,
                    to: last,
                    laser: false,
                    backdrill: false,
                });
                st.sel_via = stack.drill_pairs.len() - 1;
            }
        }
        let can = st.sel_via > 0 && st.sel_via < stack.drill_pairs.len();
        if bordered_button_enabled(ui, can, "Delete", bw)
            .on_disabled_hover_text("The standard through-all via stays")
            .clicked()
        {
            stack.drill_pairs.remove(st.sel_via);
            st.sel_via -= 1;
        }
    });
    ui.add_space(6.0);
}

/// Fill names of the template table.
const TPL_FILLS: [(ViaFill, &str); 4] = [
    (ViaFill::None, "None"),
    (ViaFill::Plugged, "Plugged"),
    (ViaFill::Filled, "Filled"),
    (ViaFill::FilledCapped, "Filled and capped"),
];

/// The Via Templates table of the Vias section: name, type (from the span),
/// From and To (drill pairs of the stack only), diameter, hole and fill. Add and Delete sit above it. An empty
/// `via_templates` shows the standard Through template; editing it stores the list.
pub(super) fn templates_tab(ui: &mut egui::Ui, stack: &mut Stackup, mm: bool) {
    use crate::pcb::props_via::span_type;
    use crate::ui_kit::table::{cell_combo, cell_ui, ColumnDef, SavedColumns, Table};
    use crate::ui_kit::{bordered_button, bordered_button_enabled};
    let k = if mm { 1.0 } else { 1.0 / 0.0254 };
    let mut list = stack.via_template_list();
    let before = list.clone();
    let sel_id = egui::Id::new("stackup_via_tpl_sel");
    let mut sel: Option<usize> = ui.data(|d| d.get_temp::<usize>(sel_id)).filter(|&i| i < list.len());
    let cu = stack.copper_layers();
    let pairs = stack.drill_pairs_or_default();

    ui.label(crate::ui_kit::bold_text("Via Templates"));
    let bw = super::view_stackup::fit_btn_width(ui, &["Add", "Delete"]);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if bordered_button(ui, "Add", bw).clicked() {
            let (from, to) = pairs.first().map_or((Layer::Top, Layer::Bottom), |d| (d.from, d.to));
            list.push(ViaTemplate {
                name: format!("Template {}", list.len() + 1),
                from,
                to,
                ..ViaTemplate::through()
            });
            sel = Some(list.len() - 1);
        }
        if bordered_button_enabled(ui, sel.is_some(), "Delete", bw).clicked() {
            if let Some(i) = sel.take() {
                list.remove(i);
            }
        }
    });
    ui.add_space(4.0);

    let defs = [
        ColumnDef::new("name", "Name", true, 120.0),
        ColumnDef::new("type", "Type", true, 80.0),
        ColumnDef::new("from", "From", true, 90.0),
        ColumnDef::new("to", "To", true, 90.0),
        ColumnDef::new("dia", "Diameter", true, 96.0),
        ColumnDef::new("hole", "Hole", true, 96.0),
        ColumnDef::new("fill", "Fill", true, 120.0),
    ];
    let mut saved = SavedColumns::load(ui.ctx(), "stackup_via_templates", &defs);
    let ids = saved.set.visible_ids(&defs);
    let mut tsel = sel;
    Table::new("stackup_via_templates", &[]).columns(&mut saved.set, &defs).show(
        ui,
        list.len(),
        &mut tsel,
        &mut |ui: &mut egui::Ui, row: usize, col: usize, rect: Rect, _: bool| {
            let mut c = cell_ui(ui, rect);
            let t = &mut list[row];
            match ids[col].as_str() {
                "name" => {
                    c.add(egui::TextEdit::singleline(&mut t.name).desired_width(110.0));
                }
                "type" => {
                    let laser = pairs
                        .iter()
                        .any(|d| d.laser && ((d.from == t.from && d.to == t.to) || (d.from == t.to && d.to == t.from)));
                    c.label(span_type(&cu, t.from, t.to, laser).name());
                }
                "from" | "to" => {
                    let is_from = ids[col] == "from";
                    // The partners of a layer are the other ends of the drill pairs that start (or end) on it.
                    let partners = |l: Layer| -> Vec<Layer> {
                        pairs
                            .iter()
                            .filter_map(|d| {
                                if d.from == l {
                                    Some(d.to)
                                } else if d.to == l {
                                    Some(d.from)
                                } else {
                                    None
                                }
                            })
                            .collect()
                    };
                    let firsts: Vec<Layer> = cu.iter().copied().filter(|l| !partners(*l).is_empty()).collect();
                    let current = if is_from { t.from } else { t.to };
                    let mut pick = current;
                    cell_combo(&mut c, (row, col), current.name(), |ui| {
                        let opts: Vec<Layer> = if is_from { firsts.clone() } else { partners(t.from) };
                        for l in opts {
                            ui.selectable_value(&mut pick, l, l.name());
                        }
                    });
                    if pick != current {
                        if is_from {
                            t.from = pick;
                            if !partners(pick).contains(&t.to) {
                                if let Some(p) = partners(pick).first() {
                                    t.to = *p;
                                }
                            }
                        } else {
                            t.to = pick;
                        }
                    }
                }
                "dia" | "hole" => {
                    let is_dia = ids[col] == "dia";
                    let mut v = (if is_dia { t.dia } else { t.hole }).mm64() * k;
                    let r = c.add(
                        egui::DragValue::new(&mut v)
                            .range(0.0..=1000.0)
                            .speed(0.01)
                            .max_decimals(3)
                            .suffix(if mm { " mm" } else { " mil" }),
                    );
                    if r.changed() {
                        let nm = Nm::from_mm(v / k);
                        if is_dia {
                            t.dia = nm
                        } else {
                            t.hole = nm
                        }
                    }
                }
                _ => {
                    let current = t.fill;
                    let text = TPL_FILLS.iter().find(|(f, _)| *f == current).map_or("None", |(_, n)| n);
                    let mut pick = current;
                    cell_combo(&mut c, (row, col), text, |ui| {
                        for (f, n) in TPL_FILLS {
                            ui.selectable_value(&mut pick, f, n);
                        }
                    });
                    t.fill = pick;
                }
            }
        },
        &mut |_, _| {},
    );
    saved.end(ui);
    sel = tsel;
    ui.data_mut(|d| match sel {
        Some(i) => d.insert_temp(sel_id, i),
        None => d.remove::<usize>(sel_id),
    });
    if list != before {
        stack.via_templates = list;
    }
}

/// The Via Types table: the stack rows with one column per via type.
pub(super) fn via_tab(ui: &mut egui::Ui, stack: &mut Stackup, st: &mut StackView, mm: bool) {
    let n = stack.drill_pairs.len();
    st.sel_via = st.sel_via.min(n.saturating_sub(1));

    let names: Vec<String> = stack.drill_pairs.iter().map(|p| via_type_name(stack, p)).collect();
    let mut defaults: Vec<f32> = LEFT_COLS.to_vec();
    defaults.extend(vec![VIA_COL_W; n]);
    let mut widths = load_widths(ui.ctx(), cols_key(), lead_key(), &defaults, LEAD);
    let left_w: f32 = widths[..LEFT_COLS.len()].iter().sum();
    let mut picked: Option<usize> = None;

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        // Header: the left titles, then the via type names (a click selects the column).
        let origin = ui.cursor().min;
        let x0 = origin.x + left_w;
        let mut head: Vec<String> = ["#", "Name", "Type", "Thickness"].iter().map(|s| s.to_string()).collect();
        head.extend(names.iter().cloned());
        let sel_col = (n > 0).then_some(LEFT_COLS.len() + st.sel_via);
        if let Some(c) = header_row(ui, cols_key(), lead_key(), &head, &mut widths, LEAD, sel_col) {
            if c >= LEFT_COLS.len() {
                picked = Some(c - LEFT_COLS.len());
            }
        }

        let mut copper_no = 0usize;
        let mut rows_y: Vec<f32> = vec![];
        for i in 0..stack.layers.len() {
            let row = stack.layers[i].clone();
            let is_copper = row.kind == StackKind::Copper;
            if is_copper {
                copper_no += 1;
            }
            let origin = ui.cursor().min;
            rows_y.push(origin.y);
            table_row(ui, ui.id().with(("via_row", i)), origin, &widths, row_fill(&row), false, |ui, c| {
                if c < LEFT_COLS.len() {
                    match c {
                        0 => {
                            if is_copper {
                                ui.label(copper_no.to_string());
                            }
                        }
                        1 => {
                            ui.label(row.name.as_str());
                        }
                        2 => {
                            let t = match row.kind {
                                StackKind::Copper => "Signal",
                                StackKind::Dielectric if row.dielectric_type.is_empty() => "Dielectric",
                                StackKind::Dielectric => row.dielectric_type.as_str(),
                                StackKind::SolderMask => "Solder Mask",
                                StackKind::Overlay => "Overlay",
                                StackKind::Paste => "Paste",
                            };
                            ui.label(t);
                        }
                        _ => {
                            ui.label(fmt_len(row.thickness, mm));
                        }
                    }
                } else {
                    // A click on a via column's cell selects that via type.
                    let j = c - LEFT_COLS.len();
                    let r = ui.interact(ui.max_rect(), ui.id().with(("via_cell", i, j)), egui::Sense::click());
                    if r.clicked() {
                        picked = Some(j);
                    }
                }
            });
        }

        // Barrels and pads, painted over the rows. The columns run from the first row to the last one.
        let top = origin.y + ROW_H;
        let bottom = rows_y.last().map(|y| y + ROW_H).unwrap_or(top);
        let painter = ui.painter();
        for (j, p) in stack.drill_pairs.iter().enumerate() {
            let cx0 = x0 + widths[LEFT_COLS.len()..LEFT_COLS.len() + j].iter().sum::<f32>();
            let col = Rect::from_min_size(pos2(cx0, top), vec2(widths[LEFT_COLS.len() + j], bottom - top));
            if j == st.sel_via {
                painter.rect_stroke(col, 0.0, Stroke::new(1.5_f32, pal::ACCENT), StrokeKind::Inside);
            }
            let Some((lo, hi)) = span_rows(stack, p) else { continue };
            let cx = col.center().x;
            let y_lo = rows_y[lo] + ROW_H / 2.0;
            let y_hi = rows_y[hi] + ROW_H / 2.0;
            painter.rect_filled(Rect::from_min_max(pos2(cx - 4.0, y_lo), pos2(cx + 4.0, y_hi)), 0.0, BARREL);
            for (r, row_y) in rows_y.iter().enumerate().take(hi + 1).skip(lo) {
                if stack.layers[r].kind == StackKind::Copper {
                    let y = row_y + ROW_H / 2.0;
                    painter.rect_filled(Rect::from_center_size(pos2(cx, y), vec2(18.0, 8.0)), 2.0, PAD);
                }
            }
        }
    });

    if let Some(j) = picked {
        st.sel_via = j;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(from: Layer, to: Layer, laser: bool) -> DrillPair {
        DrillPair {
            from,
            to,
            laser,
            backdrill: false,
        }
    }

    #[test]
    fn the_standard_through_via_is_always_first_and_follows_the_layer_count() {
        let mut s = Stackup::with_copper_layers(4);
        s.drill_pairs.clear();
        ensure_standard_via(&mut s);
        assert_eq!(s.drill_pairs, vec![pair(Layer::Top, Layer::Bottom, false)]);
        assert_eq!(via_type_name(&s, &s.drill_pairs[0]), "Thru 1:4");
        // more layers: the name follows, the pair is still Top to Bottom
        let mut six = Stackup::with_copper_layers(6);
        six.drill_pairs = vec![pair(Layer::Top, Layer::Mid(1), true), pair(Layer::Top, Layer::Bottom, false)];
        ensure_standard_via(&mut six);
        assert_eq!(six.drill_pairs.len(), 2);
        assert_eq!(six.drill_pairs[0], pair(Layer::Top, Layer::Bottom, false));
        assert_eq!(via_type_name(&six, &six.drill_pairs[0]), "Thru 1:6");
        // a second call changes nothing
        let again = six.clone();
        ensure_standard_via(&mut six);
        assert_eq!(six, again);
    }

    #[test]
    fn through_type_on_six_layers_is_named_thru_1_6() {
        let s = Stackup::with_copper_layers(6);
        assert_eq!(via_type_name(&s, &pair(Layer::Top, Layer::Bottom, false)), "Thru 1:6");
        // the reference's name for the same span, whichever end is given first
        assert_eq!(via_type_name(&s, &pair(Layer::Bottom, Layer::Top, false)), "Thru 1:6");
    }

    #[test]
    fn blind_buried_and_laser_names_follow_the_span() {
        let s = Stackup::with_copper_layers(6);
        assert_eq!(via_type_name(&s, &pair(Layer::Top, Layer::Mid(2), false)), "Blind 1:3");
        assert_eq!(via_type_name(&s, &pair(Layer::Mid(2), Layer::Mid(3), false)), "Buried 3:4");
        assert_eq!(via_type_name(&s, &pair(Layer::Top, Layer::Mid(1), true)), "Laser 1:2");
    }

    #[test]
    fn span_rows_are_the_copper_rows_in_stack_order() {
        let s = Stackup::with_copper_layers(6);
        let bottom = s.layers.iter().position(|r| r.layer == Some(Layer::Bottom)).unwrap();
        assert_eq!(span_rows(&s, &pair(Layer::Top, Layer::Bottom, false)), Some((2, bottom)));
        assert_eq!(span_rows(&s, &pair(Layer::Bottom, Layer::Top, false)), Some((2, bottom)));
        // a layer the stack lacks has no span
        assert_eq!(span_rows(&Stackup::default(), &pair(Layer::Top, Layer::Mid(5), false)), None);
    }
}
