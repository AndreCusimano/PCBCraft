//! Impedance band of the Layer Stack Manager: a row with Add
//! and Remove and the selected profile's Name, Type, Target and Tolerance, the profiles as tabs, and a table
//! with the same rows and colours as the stack-up (overlay, solder, signal, dielectric ...). The values of the
//! profile (references, width, gap, coplanar gap, impedance obtained, deviation, tolerance, Er eff, ps/mm;
//! "fx" next to Width, Gap and Coplanar gap solves that value for the target, the others kept) sit on the
//! rows of the copper layers.
//! The values come from `board::impedance`, computed on every change, not typed in.
#![allow(unused_variables, clippy::ptr_arg)]

use super::view_stackup::{fmt_len, len_drag, Level, StackView, AMBER, GREEN, RED, TAB_IMPEDANCE};
use super::view_stackup_parts::{apply_solve, Dim};
use super::view_stackup_table::{lead_key, row_fill, table_row, COL_W, LEAD};
use super::*;
use crate::board::impedance;
use crate::board::impwidth;
use crate::model::{ImpedanceKind, ImpedanceLayer, ImpedanceProfile, Layer, StackKind};
use crate::ui_kit::table::{header_row, load_widths};
use crate::units::Nm;
use eframe::egui::{self, vec2, Color32, DragValue};

/// The four profile kinds, in the order of the Type list (the calculator handles all of them).
pub(super) const KINDS: [ImpedanceKind; 4] = [
    ImpedanceKind::Single,
    ImpedanceKind::Differential,
    ImpedanceKind::CoplanarSingle,
    ImpedanceKind::CoplanarDifferential,
];

/// Name of a profile kind as the reference's Type list shows it.
pub(super) fn kind_label(k: ImpedanceKind) -> &'static str {
    match k {
        ImpedanceKind::Single => "Single",
        ImpedanceKind::Differential => "Differential",
        ImpedanceKind::CoplanarSingle => "Single-Coplanar",
        ImpedanceKind::CoplanarDifferential => "Differential-Coplanar",
    }
}

fn is_diff(k: ImpedanceKind) -> bool {
    matches!(k, ImpedanceKind::Differential | ImpedanceKind::CoplanarDifferential)
}

fn is_coplanar(k: ImpedanceKind) -> bool {
    matches!(k, ImpedanceKind::CoplanarSingle | ImpedanceKind::CoplanarDifferential)
}

/// Impedance of one layer geometry for `kind`: (the value shown, the differential value for differential
/// kinds and Z0 otherwise; and the delay in ps/mm). None when the layer is disabled or not computable.
pub(super) fn z_of(stack: &Stackup, kind: ImpedanceKind, g: &ImpedanceLayer) -> Option<(f64, f64)> {
    if !g.enabled {
        return None;
    }
    let r = impedance::calc(stack, kind, g)?;
    let z = if is_diff(kind) { r.zdiff.unwrap_or(r.z0) } else { r.z0 };
    Some((z, r.delay_ps_per_mm))
}

/// Colour of a deviation from the target: green within the tolerance, amber within twice it, red beyond.
pub(super) fn dev_color(dev: f64, tol: f64) -> Color32 {
    if dev.abs() <= tol {
        GREEN
    } else if dev.abs() <= 2.0 * tol {
        AMBER
    } else {
        RED
    }
}

/// A profile with one enabled layer per copper layer of `stack`, each at the width that meets `target`
/// (0.2 mm where no width does). The references are the adjacent copper layers.
pub(super) fn new_profile(stack: &Stackup, name: String, kind: ImpedanceKind, target: f32) -> ImpedanceProfile {
    let layers = stack
        .copper_layers()
        .into_iter()
        .map(|layer| {
            let (ref_above, ref_below) = impedance::default_refs(stack, layer);
            let base = ImpedanceLayer {
                layer,
                enabled: true,
                width: Nm::from_mm(0.2),
                gap: Nm::from_mm(0.15),
                coplanar_gap: Nm::from_mm(0.2),
                ref_above,
                ref_below,
            };
            let width = impedance::solve_width(stack, kind, &base, target as f64).unwrap_or(base.width);
            ImpedanceLayer { width, ..base }
        })
        .collect();
    ImpedanceProfile {
        name,
        kind,
        target_ohm: target,
        tolerance_pct: 10.0,
        layers,
        ..Default::default()
    }
}

/// The default impedance profiles of a stack-up: 50 ohm single-ended and 90 ohm differential (USB-like).
#[cfg(test)]
pub(super) fn demo_profiles(stack: &Stackup) -> Vec<ImpedanceProfile> {
    vec![
        new_profile(stack, "50R SE".into(), ImpedanceKind::Single, 50.0),
        new_profile(stack, "90R USB".into(), ImpedanceKind::Differential, 90.0),
    ]
}

/// Net class and pair names typed in "Applies to": comma separated, trimmed, without repeats.
fn parse_names(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for n in text.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !out.iter().any(|x| x == n) {
            out.push(n.to_string());
        }
    }
    out
}

/// Widths (px) of the impedance table: #, Name, Type, On, Top ref, Bottom ref, Width, Gap, Coplanar gap,
/// Impedance, Deviation, Tolerance, Er eff, ps/mm. All the same but "#".
pub(super) const IMP_COLS: [f32; 14] = [30.0, COL_W, COL_W, COL_W, COL_W, COL_W, COL_W, COL_W, COL_W, COL_W, COL_W, COL_W, COL_W, COL_W];
const IMP_HEAD: [&str; 14] = [
    "#",
    "Name",
    "Type",
    "On",
    "Top Ref",
    "Bottom Ref",
    "Width",
    "Gap",
    "Coplanar gap",
    "Impedance",
    "Deviation",
    "Tolerance",
    "Er eff",
    "ps/mm",
];
/// Room (px) the "fx" button takes after a value box in a table cell.
const FX_W: f32 = 30.0;

fn cols_key() -> &'static str {
    "stackup_cols_impedance"
}

/// For each row of the stack, the index of the profile layer that sits on it (the copper rows the profile has a
/// layer for); the other rows carry no values.
pub(super) fn row_layers(stack: &Stackup, prof: &ImpedanceProfile) -> Vec<Option<usize>> {
    stack
        .layers
        .iter()
        .map(|r| {
            if r.kind == StackKind::Copper {
                r.layer.and_then(|l| prof.layers.iter().position(|g| g.layer == l))
            } else {
                None
            }
        })
        .collect()
}

/// Type shown for a stack row (as in the Stackup table).
fn row_type(row: &crate::model::StackLayer) -> String {
    match row.kind {
        StackKind::Copper => "Signal".into(),
        StackKind::SolderMask => "Solder Mask".into(),
        StackKind::Overlay => "Overlay".into(),
        StackKind::Paste => "Paste".into(),
        StackKind::Dielectric if row.dielectric_type.is_empty() => "Dielectric".into(),
        StackKind::Dielectric => row.dielectric_type.clone(),
    }
}

/// For fixed-width groups of `widths` laid out in rows `avail` px wide with `gap` between them: true for each
/// group that starts a new row (a group that does not fit moves whole to the next row).
pub(super) fn flow_breaks(widths: &[f32], avail: f32, gap: f32) -> Vec<bool> {
    let mut x = 0.0;
    widths
        .iter()
        .map(|w| {
            let wrap = x > 0.0 && x + w > avail;
            x = if wrap { *w + gap } else { x + w + gap };
            wrap
        })
        .collect()
}

/// A profile tab: filled when selected, outlined.
fn profile_tab(ui: &mut egui::Ui, selected: bool, text: &str) -> egui::Response {
    let fill = if selected { crate::ui_kit::pal::SEL } else { crate::ui_kit::pal::BUTTON };
    let stroke = egui::Stroke::new(1.2_f32, if selected { crate::ui_kit::pal::ACCENT } else { Color32::from_gray(0x80) });
    ui.add(
        egui::Button::new(egui::RichText::new(text).size(13.5))
            .fill(fill)
            .stroke(stroke)
            .min_size(vec2(90.0, 24.0)),
    )
}

/// Top of the band, under the title: Add and Remove, the selected profile's settings, the profile tabs and the
/// "Applies to" row. Fixed above the table.
pub(super) fn impedance_head(ui: &mut egui::Ui, stack: &mut Stackup, st: &mut StackView, tags: &[impwidth::NetTag]) {
    use crate::ui_kit::{bordered_button, bordered_button_enabled};
    st.profile = st.profile.min(stack.impedance.len().saturating_sub(1));
    // Fixed-width groups flow into rows: a group that does not fit moves whole to the next row.
    let has = !stack.impedance.is_empty();
    let bw = super::view_stackup::fit_btn_width(ui, &["Add", "Remove"]);
    let widths = [bw, bw, 150.0, 112.0, 88.0, 78.0];
    let breaks = flow_breaks(if has { &widths } else { &widths[..2] }, ui.available_width(), 8.0);
    ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
    ui.horizontal_wrapped(|ui| {
        for g in 0..if has { 6 } else { 2 } {
            if breaks[g] {
                ui.end_row();
            }
            ui.allocate_ui_with_layout(vec2(widths[g], 26.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                match g {
                    0 => {
                        if bordered_button(ui, "Add", bw).clicked() {
                            let name = format!("Profile {}", stack.impedance.len() + 1);
                            let p = new_profile(stack, name, ImpedanceKind::Single, 50.0);
                            stack.impedance.push(p);
                            st.profile = stack.impedance.len() - 1;
                            st.sel_layer = 0;
                        }
                    }
                    1 => {
                        if bordered_button_enabled(ui, has, "Remove", bw).clicked() {
                            stack.impedance.remove(st.profile.min(stack.impedance.len() - 1));
                            st.profile = st.profile.saturating_sub(1);
                            st.sel_layer = 0;
                        }
                    }
                    _ => {
                        let Some(prof) = stack.impedance.get_mut(st.profile) else { return };
                        match g {
                            2 => {
                                ui.label("Name");
                                ui.add(egui::TextEdit::singleline(&mut prof.name).desired_width(96.0));
                            }
                            3 => {
                                crate::ui_kit::table::cell_combo(ui, "imp_kind", kind_label(prof.kind), |ui| {
                                    for k in KINDS {
                                        ui.selectable_value(&mut prof.kind, k, kind_label(k));
                                    }
                                });
                            }
                            4 => {
                                ui.add(
                                    DragValue::new(&mut prof.target_ohm)
                                        .range(1.0..=500.0)
                                        .speed(0.1)
                                        .min_decimals(1)
                                        .max_decimals(1)
                                        .suffix(" ohm"),
                                )
                                .on_hover_text("Target impedance");
                            }
                            _ => {
                                ui.add(
                                    DragValue::new(&mut prof.tolerance_pct)
                                        .range(0.0..=50.0)
                                        .speed(0.1)
                                        .min_decimals(1)
                                        .max_decimals(1)
                                        .suffix(" %"),
                                )
                                .on_hover_text("Tolerance");
                            }
                        }
                    }
                }
            });
        }
    });
    ui.add_space(4.0);
    // The profile tabs, on one row (scrolls sideways when they do not fit); "None" (grey, not selectable)
    // when there is no profile.
    egui::ScrollArea::horizontal().id_salt("imp_tabs").auto_shrink([false, true]).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if stack.impedance.is_empty() {
                ui.add(egui::Label::new(egui::RichText::new("None").color(crate::ui_kit::pal::WEAK)).selectable(false));
            }
            for i in 0..stack.impedance.len() {
                let name = stack.impedance[i].name.clone();
                if profile_tab(ui, st.profile == i, &name).clicked() {
                    st.profile = i;
                    st.sel_layer = 0;
                }
            }
        });
    });
    ui.add_space(4.0);
}

/// "Applies to" of the selected profile, drawn in the Properties panel: the net classes and differential
/// pairs routed with this profile. The typed text is kept while editing and re-read when the list changes
/// elsewhere (an MCP call, undo).
pub(super) fn applies_to_ui(ui: &mut egui::Ui, stack: &mut Stackup, st: &StackView, tags: &[impwidth::NetTag]) {
    let pi = st.profile;
    let Some(prof) = stack.impedance.get_mut(pi) else { return };
    let applies_id = egui::Id::new(("imp_applies", pi));
    let joined = prof.applies_to.join(", ");
    let affected = impwidth::affected_nets(tags, &prof.applies_to);
    let affected_names: Vec<&str> = tags.iter().filter(|t| affected.contains(&t.id)).map(|t| t.name.as_str()).collect();
    ui.label(crate::ui_kit::bold_text("Applies to"));
    let (_, mut text) = ui
        .data_mut(|d| d.get_temp::<(String, String)>(applies_id))
        .filter(|(s, _)| *s == joined)
        .unwrap_or((joined.clone(), joined.clone()));
    let r = ui.add(
        egui::TextEdit::multiline(&mut text)
            .desired_rows(2)
            .desired_width(crate::ui_kit::FORM_VALUE_W)
            .hint_text("net classes and pair names, comma separated"),
    );
    if r.changed() {
        prof.applies_to = parse_names(&text);
    }
    let now = prof.applies_to.join(", ");
    ui.data_mut(|d| d.insert_temp(applies_id, (now, text)));
    if affected_names.is_empty() {
        ui.label("Nets: none");
    } else {
        ui.add(egui::Label::new(format!("Nets {}: {}", affected_names.len(), affected_names.join(", "))).wrap());
    }
}

/// The selected profile's table: the stack's rows in the stack's colours, the profile's values on the copper rows.
pub(super) fn impedance_table(ui: &mut egui::Ui, stack: &mut Stackup, st: &mut StackView, mm: bool) {
    if stack.impedance.is_empty() {
        return;
    }
    st.profile = st.profile.min(stack.impedance.len() - 1);
    let pi = st.profile;
    let mut prof = stack.impedance[pi].clone();
    let kind = prof.kind;
    let diff = is_diff(kind);
    let coplanar = is_coplanar(kind);
    let target = prof.target_ohm as f64;
    let tol = prof.tolerance_pct as f64;
    let copper = stack.copper_layers();
    let rows = row_layers(stack, &prof);
    let mut devs: Vec<(f64, String)> = vec![];
    let mut fx: Option<(usize, Dim)> = None;
    let mut widths = load_widths(ui.ctx(), cols_key(), lead_key(), &IMP_COLS, LEAD);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let head: Vec<String> = IMP_HEAD.iter().map(|s| s.to_string()).collect();
        header_row(ui, cols_key(), lead_key(), &head, &mut widths, LEAD, None);
        let mut copper_no = 0usize;
        for (i, row) in stack.layers.iter().enumerate() {
            if row.kind == StackKind::Copper {
                copper_no += 1;
            }
            let j = rows[i];
            // Computed on the layer as it is at the start of the frame.
            let geom = j.map(|j| prof.layers[j].clone());
            let res = geom.as_ref().filter(|g| g.enabled).and_then(|g| impedance::calc(stack, kind, g));
            let z = geom.as_ref().and_then(|g| z_of(stack, kind, g)).map(|(z, _)| z);
            let dev = z.filter(|_| target > 0.0).map(|z| (z - target) / target * 100.0);
            if let (Some(d), Some(g)) = (dev, &geom) {
                devs.push((d, g.layer.name()));
            }
            let origin = ui.cursor().min;
            let resp = table_row(
                ui,
                ui.id().with(("imp_row", i)),
                origin,
                &widths,
                row_fill(row),
                j.is_some() && st.sel_layer == j.unwrap_or(0),
                |ui, c| {
                    match c {
                        0 => {
                            if row.kind == StackKind::Copper {
                                ui.label(copper_no.to_string());
                            }
                        }
                        1 => {
                            ui.label(row.name.as_str());
                        }
                        2 => {
                            ui.label(row_type(row));
                        }
                        _ => {}
                    }
                    let (Some(j), Some(geom)) = (j, &geom) else { return };
                    if c < 3 {
                        return;
                    }
                    match c {
                        3 => {
                            ui.checkbox(&mut prof.layers[j].enabled, "");
                        }
                        4 => ref_combo(ui, ("ref_above", j), &mut prof.layers[j].ref_above, &copper),
                        5 => ref_combo(ui, ("ref_below", j), &mut prof.layers[j].ref_below, &copper),
                        6 => {
                            let (new, clicked) = value_fx(ui, "Set the width that gives the target impedance, the gap kept", |ui| {
                                len_drag(ui, geom.width.mm64(), mm, 0.01, 20.0, 0.005)
                            });
                            if let Some(w) = new {
                                prof.layers[j].width = Nm::from_mm(w);
                            }
                            if clicked {
                                fx = Some((j, Dim::Width));
                            }
                        }
                        7 => {
                            if diff {
                                let (new, clicked) = value_fx(ui, "Set the gap that gives the target impedance, the width kept", |ui| {
                                    len_drag(ui, geom.gap.mm64(), mm, 0.01, 10.0, 0.005)
                                });
                                if let Some(g) = new {
                                    prof.layers[j].gap = Nm::from_mm(g);
                                }
                                if clicked {
                                    fx = Some((j, Dim::Gap));
                                }
                            }
                        }
                        8 => {
                            if coplanar {
                                let (new, clicked) = value_fx(ui, "Set the coplanar gap that gives the target impedance, the width and gap kept", |ui| {
                                    len_drag(ui, geom.coplanar_gap.mm64(), mm, 0.01, 10.0, 0.005)
                                });
                                if let Some(g) = new {
                                    prof.layers[j].coplanar_gap = Nm::from_mm(g);
                                }
                                if clicked {
                                    fx = Some((j, Dim::CoplanarGap));
                                }
                            }
                        }
                        9 => {
                            ui.label(z.map_or("-".to_string(), |z| format!("{z:.2} ohm")));
                        }
                        10 => match dev {
                            Some(d) => {
                                ui.colored_label(dev_color(d, tol), format!("{d:+.1} %"));
                            }
                            None => {
                                ui.label("-");
                            }
                        },
                        11 => match dev {
                            Some(d) => {
                                ui.colored_label(dev_color(d, tol), if d.abs() <= tol { "OK" } else { "Out" });
                            }
                            None => {
                                ui.label("-");
                            }
                        },
                        12 => {
                            ui.label(res.as_ref().map_or("-".to_string(), |r| format!("{:.3}", r.er_eff)));
                        }
                        _ => {
                            ui.label(res.as_ref().map_or("-".to_string(), |r| format!("{:.2}", r.delay_ps_per_mm)));
                        }
                    }
                },
            );
            if resp.clicked() {
                if let Some(j) = j {
                    st.sel_layer = j;
                }
            }
        }
    });
    if let Some((dev, name)) = devs.iter().max_by(|a, b| a.0.abs().total_cmp(&b.0.abs())) {
        ui.add_space(6.0);
        ui.label(format!("Worst deviation {dev:+.1} % on {name} (tolerance {tol:.1} %)"));
    }
    st.sel_layer = st.sel_layer.min(prof.layers.len().saturating_sub(1));
    if prof != stack.impedance[pi] {
        stack.impedance[pi] = prof;
    }
    if let Some((j, dim)) = fx {
        st.set_result(TAB_IMPEDANCE, fx_result(stack, pi, j, dim, mm), Level::Info);
    }
}

/// The message of an fx press: the value that gives the profile's target, or why no value does (the stack is
/// then unchanged). Solves and applies the value on success.
pub(super) fn fx_result(stack: &mut Stackup, pi: usize, j: usize, dim: Dim, mm: bool) -> Result<String, String> {
    let target = stack.impedance[pi].target_ohm;
    let v = apply_solve(stack, pi, j, dim)?;
    Ok(format!(
        "{} {}: {} gives {:.1} ohm",
        stack.impedance[pi].layers[j].layer.name(),
        dim.label(),
        fmt_len(v, mm),
        target
    ))
}

/// The small "fx" button next to Width, Gap and Coplanar gap; true when clicked.
fn fx_button(ui: &mut egui::Ui, hint: &str) -> bool {
    ui.add(egui::Button::new("fx").small()).on_hover_text(hint).clicked()
}

/// A value box and its "fx" button in one table cell. The value box takes the room the button leaves, so
/// both stay inside the column (a plain DragValue takes the whole cell). Returns what `value` gives and
/// whether fx was clicked.
fn value_fx<R>(ui: &mut egui::Ui, hint: &str, value: impl FnOnce(&mut egui::Ui) -> R) -> (R, bool) {
    let mut clicked = false;
    let r = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.spacing_mut().interact_size.x = (ui.available_width() - FX_W - 4.0).max(40.0);
            let r = value(ui);
            clicked = fx_button(ui, hint);
            r
        })
        .inner;
    (r, clicked)
}

/// Reference plane combo: None or one of the copper layers.
pub(super) fn ref_combo(ui: &mut egui::Ui, salt: (&'static str, usize), value: &mut Option<Layer>, copper: &[Layer]) {
    let shown = value.map(|l| l.name()).unwrap_or_else(|| "None".into());
    let mut sel = *value;
    crate::ui_kit::table::cell_combo(ui, salt, shown, |ui| {
        ui.selectable_value(&mut sel, None, "None");
        for l in copper {
            ui.selectable_value(&mut sel, Some(*l), l.name());
        }
    });
    if sel != *value {
        *value = sel;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each profile layer gets its references from the adjacent copper layers (the outer layers have one).
    #[test]
    fn groups_wrap_whole_and_never_overflow_a_row() {
        let w = [90.0, 90.0, 210.0, 170.0];
        assert_eq!(flow_breaks(&w, 1000.0, 8.0), vec![false; 4]);
        assert_eq!(flow_breaks(&w, 400.0, 8.0), vec![false, false, true, false]);
        assert_eq!(flow_breaks(&w, 50.0, 8.0), vec![false, true, true, true]);
    }

    #[test]
    fn profile_layers_take_the_adjacent_copper_as_reference() {
        let stack = Stackup::with_copper_layers(6);
        let p = new_profile(&stack, "50R".into(), ImpedanceKind::Single, 50.0);
        assert_eq!(p.layers.len(), 6);
        let top = &p.layers[0];
        assert_eq!((top.layer, top.ref_above, top.ref_below), (Layer::Top, None, Some(Layer::Mid(1))));
        let mid = &p.layers[2];
        assert_eq!(
            (mid.layer, mid.ref_above, mid.ref_below),
            (Layer::Mid(2), Some(Layer::Mid(1)), Some(Layer::Mid(3)))
        );
    }

    /// The width a profile layer is given meets its target: the impedance obtained on the inner (stripline)
    /// layers is within half an ohm of the 50 ohm target.
    #[test]
    fn inner_layers_of_a_50_ohm_profile_meet_the_target() {
        let stack = Stackup::with_copper_layers(6);
        let p = new_profile(&stack, "50R".into(), ImpedanceKind::Single, 50.0);
        for g in &p.layers[1..5] {
            let (z, _) = z_of(&stack, ImpedanceKind::Single, g).expect("inner layer is computable");
            assert!((z - 50.0).abs() < 0.5, "{:?} gives {z}", g.layer);
        }
    }

    /// The table has one row per stack row; the values sit on the copper rows only, in stack order.
    #[test]
    fn profile_values_sit_on_the_copper_rows() {
        let stack = Stackup::with_copper_layers(4);
        let p = new_profile(&stack, "50R".into(), ImpedanceKind::Single, 50.0);
        let rows = row_layers(&stack, &p);
        assert_eq!(rows.len(), stack.layers.len());
        for (row, j) in stack.layers.iter().zip(&rows) {
            assert_eq!(j.is_some(), row.kind == StackKind::Copper, "{}", row.name);
            if let Some(j) = j {
                assert_eq!(Some(p.layers[*j].layer), row.layer);
            }
        }
        assert_eq!(rows.iter().flatten().count(), 4);
    }

    #[test]
    fn initial_columns_are_equal_but_the_first() {
        assert!(IMP_COLS[1..].iter().all(|w| *w == IMP_COLS[1]));
        assert_eq!(IMP_COLS.len(), IMP_HEAD.len());
    }

    /// The "Solved width" column (and its Use button) is gone: fx on Width, Gap and Coplanar gap does its job.
    #[test]
    fn headers_have_no_solved_width_column() {
        assert!(!IMP_HEAD.iter().any(|h| h.contains("Solved")));
        assert_eq!(IMP_HEAD.len(), 14);
        for dim in ["Width", "Gap", "Coplanar gap"] {
            assert!(IMP_HEAD.contains(&dim), "{dim}");
        }
    }

    #[test]
    fn kind_labels_follow_the_type_list() {
        assert_eq!(kind_label(ImpedanceKind::Single), "Single");
        assert_eq!(kind_label(ImpedanceKind::CoplanarDifferential), "Differential-Coplanar");
        assert_eq!(dev_color(0.5, 1.0), GREEN);
        assert_eq!(dev_color(1.5, 1.0), AMBER);
        assert_eq!(dev_color(3.0, 1.0), RED);
    }
}
