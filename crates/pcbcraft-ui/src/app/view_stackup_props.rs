//! Properties of a stack-up document (reference 100120), one box per band at the band's right edge
//! (`view_stackup.rs`, `props_panel`): the Stackup band shows the Board block (symmetry, layer and dielectric
//! counts, conductive, dielectric and total thickness) and the selected layer; the Impedance band shows the
//! selected profile (Description, Type, Target Z, Tolerance) and its "Applies to"; the Via Types band shows the
//! selected via type. Edits join the view's undo history like the views' edits do.
#![allow(unused_variables, clippy::ptr_arg)]

use super::view_stackup::{len_drag, StackView};
use super::view_stackup_imp::{kind_label, KINDS};
use super::view_stackup_via::via_type_name;
use crate::model::{Layer, StackKind, StackLayer, Stackup};
use crate::ui_kit::bold_text;

/// Label column of this panel (px): narrower than the shared `prop_row` so the panel can stay slim.
const LABEL_W: f32 = 100.0;
/// Width of the text fields and combos of this panel.
const FIELD_W: f32 = 104.0;

fn prop_row<R>(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(LABEL_W, 22.0), egui::Sense::hover());
        ui.painter().text(
            r.right_center() - egui::vec2(4.0, 0.0),
            egui::Align2::RIGHT_CENTER,
            label,
            egui::FontId::proportional(13.0),
            crate::ui_kit::pal::TEXT,
        );
        add(ui)
    })
    .inner
}
use crate::units::Nm;
use eframe::egui::{self, DragValue};

/// Totals of a stack for the Board block: layer counts and the thickness of each kind of row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Totals {
    pub copper_layers: usize,
    pub dielectrics: usize,
    pub copper: Nm,
    pub dielectric: Nm,
    pub total: Nm,
}

/// Totals of `stack`. The total is the sum of all rows (masks and overlays add nothing).
pub(super) fn totals(stack: &Stackup) -> Totals {
    let mut t = Totals {
        copper_layers: 0,
        dielectrics: 0,
        copper: Nm::ZERO,
        dielectric: Nm::ZERO,
        total: stack.total_thickness(),
    };
    for l in &stack.layers {
        match l.kind {
            StackKind::Copper => {
                t.copper_layers += 1;
                t.copper += l.thickness;
            }
            StackKind::Dielectric => {
                t.dielectrics += 1;
                t.dielectric += l.thickness;
            }
            _ => {}
        }
    }
    t
}

/// Whether the stack mirrors about its centre: the dielectrics (same thickness and Dk) and the copper
/// foils (same thickness) match row for row from either end, within 1 um. The same rule as the warp check
/// of `board::stackup_ops`, here as a yes or no.
pub(super) fn is_symmetric(stack: &Stackup) -> bool {
    let near = |a: Nm, b: Nm| (a.0 - b.0).abs() <= 1_000;
    let diel: Vec<&StackLayer> = stack.layers.iter().filter(|l| l.kind == StackKind::Dielectric).collect();
    let diel_ok = diel
        .iter()
        .zip(diel.iter().rev())
        .all(|(a, b)| near(a.thickness, b.thickness) && (a.dk - b.dk).abs() < 0.01);
    let copper: Vec<Nm> = stack.layers.iter().filter(|l| l.kind == StackKind::Copper).map(|l| l.thickness).collect();
    let copper_ok = copper.iter().zip(copper.iter().rev()).all(|(a, b)| near(*a, *b));
    diel_ok && copper_ok
}

/// A thickness in mm with up to five decimals and no trailing zeros ("0.21001mm", "0.0762mm").
pub(super) fn fmt_mm_trim(n: Nm) -> String {
    let s = format!("{:.5}", n.mm64());
    let t = s.trim_end_matches('0').trim_end_matches('.');
    format!("{t} mm")
}

/// The Stackup band's Properties: the Board block, then the selected layer (its name, type, material,
/// thickness and, for dielectrics and masks, Dk and Df). Edits change `stack`.
pub(super) fn stackup_props_ui(ui: &mut egui::Ui, stack: &mut Stackup, st: &mut StackView, mm: bool) {
    let t = totals(stack);
    ui.label(bold_text("Board"));
    let mut symmetric = is_symmetric(stack);
    prop_row(ui, "Symmetric", |ui| ui.add_enabled(false, egui::Checkbox::new(&mut symmetric, "")));
    prop_row(ui, "Layers", |ui| ui.label(t.copper_layers.to_string()));
    prop_row(ui, "Dielectrics", |ui| ui.label(t.dielectrics.to_string()));
    prop_row(ui, "Conductive", |ui| ui.label(fmt_mm_trim(t.copper)));
    prop_row(ui, "Dielectric", |ui| ui.label(fmt_mm_trim(t.dielectric)));
    prop_row(ui, "Total", |ui| ui.label(fmt_mm_trim(t.total)));
    ui.add_space(8.0);

    if let Some(row) = stack.layers.get_mut(st.sel_row) {
        ui.label(bold_text("Layer"));
        prop_row(ui, "Name", |ui| ui.add(egui::TextEdit::singleline(&mut row.name).desired_width(FIELD_W)));
        prop_row(ui, "Type", |ui| ui.label(row.kind.label()));
        prop_row(ui, "Material", |ui| ui.label(if row.material.is_empty() { "-" } else { row.material.as_str() }));
        if let Some(th) = prop_row(ui, "Thickness", |ui| len_drag(ui, row.thickness.mm64(), mm, 0.0, 100.0, 0.005)) {
            row.thickness = Nm::from_mm(th);
        }
        if matches!(row.kind, StackKind::Dielectric | StackKind::SolderMask) {
            prop_row(ui, "Dk", |ui| ui.add(DragValue::new(&mut row.dk).range(1.0..=20.0).speed(0.01).max_decimals(2)));
            prop_row(ui, "Df", |ui| {
                ui.add(DragValue::new(&mut row.df).range(0.0..=1.0).speed(0.0005).max_decimals(4))
            });
        }
    }
}

/// The Impedance band's Properties: the selected profile's Description, Type, Target Z and Tolerance, and its
/// "Applies to" (net classes and pairs).
pub(super) fn impedance_props_ui(ui: &mut egui::Ui, stack: &mut Stackup, st: &mut StackView, tags: &[crate::board::impwidth::NetTag]) {
    if stack.impedance.is_empty() {
        ui.label(egui::RichText::new("No impedance profile").color(crate::ui_kit::pal::WEAK));
        return;
    }
    st.profile = st.profile.min(stack.impedance.len() - 1);
    let p = &mut stack.impedance[st.profile];
    ui.label(bold_text("Impedance Profile"));
    prop_row(ui, "Description", |ui| ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(FIELD_W)));
    prop_row(ui, "Type", |ui| {
        crate::ui_kit::combo(ui, "props_kind", kind_label(p.kind), crate::ui_kit::ComboW::Medium, |ui| {
            for k in KINDS {
                ui.selectable_value(&mut p.kind, k, kind_label(k));
            }
        });
    });
    prop_row(ui, "Target Z", |ui| {
        ui.add(DragValue::new(&mut p.target_ohm).range(1.0..=500.0).speed(0.1).max_decimals(1).suffix(" ohm"))
    });
    prop_row(ui, "Tolerance", |ui| {
        ui.add(DragValue::new(&mut p.tolerance_pct).range(0.0..=50.0).speed(0.1).max_decimals(1).suffix(" %"))
    });
    super::view_stackup_imp::applies_to_ui(ui, stack, st, tags);
}

/// The Via Types band's Properties: the selected via type's name, its From and To layers (copper), Laser and
/// Backdrill.
pub(super) fn via_props_ui(ui: &mut egui::Ui, stack: &mut Stackup, st: &mut StackView, mm: bool) {
    let Some(i) = (st.sel_via < stack.drill_pairs.len()).then_some(st.sel_via) else {
        ui.label(egui::RichText::new("No via type selected").color(crate::ui_kit::pal::WEAK));
        return;
    };
    let cu = stack.copper_layers();
    let name = via_type_name(stack, &stack.drill_pairs[i]);
    let p = &mut stack.drill_pairs[i];
    ui.label(bold_text("Via Type"));
    prop_row(ui, "Name", |ui| ui.label(name));
    for (salt, label, which) in [("via_from", "From", 0u8), ("via_to", "To", 1u8)] {
        let cur = if which == 0 { p.from } else { p.to };
        prop_row(ui, label, |ui| {
            let mut sel: Layer = cur;
            crate::ui_kit::combo(ui, salt, cur.name(), crate::ui_kit::ComboW::Medium, |ui| {
                for l in &cu {
                    ui.selectable_value(&mut sel, *l, l.name());
                }
            });
            if which == 0 {
                p.from = sel;
            } else {
                p.to = sel;
            }
        });
    }
    prop_row(ui, "Laser", |ui| ui.checkbox(&mut p.laser, ""));
    prop_row(ui, "Backdrill", |ui| ui.checkbox(&mut p.backdrill, ""));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_layer_totals_add_up_to_the_board_thickness() {
        let s = Stackup::with_copper_layers(6);
        let t = totals(&s);
        assert_eq!(t.copper_layers, 6);
        assert_eq!(t.dielectrics, 5);
        assert_eq!(t.copper, Nm::from_mm(0.21));
        assert_eq!(t.dielectric, Nm::from_mm(1.37));
        assert_eq!(t.total, Nm::from_mm(1.6));
        // the masks make up the rest: 2 x 0.01 mm
        assert_eq!(t.total - t.copper - t.dielectric, Nm::from_mm(0.02));
    }

    #[test]
    fn the_default_stacks_are_symmetric_and_a_thinned_dielectric_is_not() {
        for n in [2usize, 4, 6] {
            assert!(is_symmetric(&Stackup::with_copper_layers(n)), "{n} layers");
        }
        let mut s = Stackup::with_copper_layers(6);
        let d = s.layers.iter().position(|l| l.kind == StackKind::Dielectric).unwrap();
        s.layers[d].thickness = Nm::from_mm(0.3);
        assert!(!is_symmetric(&s));
    }

    #[test]
    fn thickness_text_has_no_trailing_zeros() {
        assert_eq!(fmt_mm_trim(Nm::from_mm(0.21)), "0.21 mm");
        assert_eq!(fmt_mm_trim(Nm::from_mm(0.0762)), "0.0762 mm");
        assert_eq!(fmt_mm_trim(Nm::from_mm(1.6)), "1.6 mm");
        assert_eq!(fmt_mm_trim(Nm::ZERO), "0 mm");
    }
}
