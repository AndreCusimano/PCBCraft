//! Properties of a placed component in the PCB editor: the General tab with Location,
//! Properties, Footprint, Schematic link and Pads sections, and the Parameters tab. The panel edits
//! the placed `Footprint` (position, rotation, side, lock, designator, comment, pad nets); its
//! definition in `Pcb::fp_defs` is read only. Each change is one undo step (`panels` pushes it).

use super::{PcbSel, PcbState};
use crate::model::*;
use crate::ui_kit;
use crate::ui_kit::mixed;
use crate::ui_kit::section_mem;
use crate::ui_kit::table;
use crate::units::Pt;
use eframe::egui::{self, Id, Ui};

/// Egui memory key of the open tab (0 General, 1 Parameters, 2 Pads).
const TAB_KEY: &str = "fp_props_tab";

/// Area of the courtyard box in mm² (`FootprintDef::courtyard`); 0 without a definition.
pub fn courtyard_area_mm2(def: Option<&FootprintDef>) -> f64 {
    let Some(d) = def else { return 0.0 };
    let w = (d.courtyard[1][0].0 - d.courtyard[0][0].0) as f64 / 1e6;
    let h = (d.courtyard[1][1].0 - d.courtyard[0][1].0) as f64 / 1e6;
    w.max(0.0) * h.max(0.0)
}

/// A board point (nm) in the display origin's frame, in mm, y up (the same frame as `origin::to_user`).
pub(super) fn to_display(p: Pt, origin: Pt) -> (f64, f64) {
    ((p[0] - origin[0]).mm64(), (origin[1] - p[1]).mm64())
}

/// Number of 3D bodies of a footprint definition (0 without one).
fn pcb_bodies_len(def: &Option<FootprintDef>) -> usize {
    def.as_ref().map_or(0, |d| d.bodies.len())
}

/// The Classes table of a component (`props_classes`), shown as Kind | Name | Source, in the form's width.
fn props_classes_table(ui: &mut Ui, rows: &[super::props_classes::ClassRow]) {
    super::props_classes::show_form(ui, rows);
}

#[cfg(test)]
mod origin_tests {
    use super::*;
    use crate::units::Nm;

    #[test]
    fn display_frame_has_y_up_from_the_origin() {
        // Origin at (0, 60 mm): a point 10 mm below it on the sheet (y grows downward) is at y = 10 mm, up.
        let o = [Nm::ZERO, Nm::from_mm(60.0)];
        let (x, y) = to_display([Nm::from_mm(14.0), Nm::from_mm(50.0)], o);
        assert!((x - 14.0).abs() < 1e-9 && (y - 10.0).abs() < 1e-9, "got {x}, {y}");
        // A point above the origin (smaller board y) is positive.
        let (_, y2) = to_display([Nm::from_mm(0.0), Nm::from_mm(52.54)], o);
        assert!((y2 - 7.46).abs() < 1e-6);
    }
}

/// Rotation kept in [0, 360).
pub fn normalise_rot(deg: f32) -> f32 {
    deg.rem_euclid(360.0)
}

/// The designators the Design Item ID "..." replaces (Replace Component): every selected footprint when the
/// selection holds several, else footprint `i` (the component shown) alone.
pub fn replace_designators(pcb: &Pcb, st: &PcbState, i: usize) -> Vec<String> {
    let mut out: Vec<String> = super::selection::selected(st)
        .iter()
        .filter_map(|s| match s {
            PcbSel::Fp(j) => pcb.footprints.get(*j).map(|x| x.designator.clone()),
            _ => None,
        })
        .collect();
    if out.is_empty() {
        out.extend(pcb.footprints.get(i).map(|x| x.designator.clone()));
    }
    out
}

/// Rows of the Parameters tab: name and value, read only.
pub fn parameters(f: &Footprint, def: Option<&FootprintDef>) -> Vec<(&'static str, String)> {
    let or_dash = |s: &str| if s.is_empty() { "-".to_string() } else { s.to_string() };
    vec![
        ("Designator", or_dash(&f.designator)),
        ("Comment", or_dash(&f.comment)),
        ("Footprint", or_dash(&f.footprint)),
        ("Library component", or_dash(&f.component)),
        ("Description", or_dash(def.map_or("", |d| d.description.as_str()))),
        ("Pads", def.map_or(0, |d| d.pads.len()).to_string()),
        ("Layer", if f.bottom { "Bottom Layer" } else { "Top Layer" }.to_string()),
        ("Locked", if f.locked { "Yes" } else { "No" }.to_string()),
    ]
}

/// A row of the Pads tab: the pad number with its layer and shape/size, from the definition.
struct PadRow {
    number: String,
    layer: &'static str,
    shape: String,
}

fn pad_layer_name(l: PadLayers) -> &'static str {
    match l {
        PadLayers::Top => "Top Layer",
        PadLayers::Bottom => "Bottom Layer",
        PadLayers::Through => "Multi-Layer",
    }
}

/// The Pads tab: Pad | Net (a combo, as before) | Layer | Shape / Size. Returns true when a net changed.
fn pads_tab(ui: &mut Ui, f: &mut Footprint, rows: &[PadRow], nets: &[(NetId, String)], cols: &mut std::collections::HashMap<String, table::ColumnSet>) -> bool {
    if rows.is_empty() {
        ui.weak("No pads");
        return false;
    }
    let mut changed = false;
    let defs = [
        table::ColumnDef::new("pad", "Pad", true, 60.0),
        table::ColumnDef::new("net", "Net", true, 180.0),
        table::ColumnDef::new("layer", "Layer", true, 100.0),
        table::ColumnDef::new("shape", "Shape / Size", true, 170.0),
    ];
    let before = table::table_state(cols, "fp_pads").clone();
    let mut state = std::mem::take(table::table_state(cols, "fp_pads"));
    let ids = state.visible_ids(&defs);
    let view = table::ListOrder::new(ui.ctx(), "fp_pads", &ids, rows.len(), &["pad", "net", "layer", "shape"], |i, c| {
        table::SortVal::Text(match c {
            "pad" => rows[i].number.clone(),
            "net" => {
                let net = f.pad_nets.iter().find(|(p, _)| *p == rows[i].number).map_or(NetId::NONE, |(_, n)| *n);
                nets.iter().find(|(id, _)| *id == net).map_or("No Net", |(_, n)| n.as_str()).to_string()
            }
            "layer" => rows[i].layer.to_string(),
            _ => rows[i].shape.clone(),
        })
    });
    let mut clicked: Option<usize> = None;
    let mut sel = None;
    let table = view.apply(table::Table::new("fp_pads", &[]).not_selectable().columns(&mut state, &defs), &mut clicked);
    crate::ui_kit::in_form(ui, |ui| {
        table.show(
            ui,
            rows.len(),
            &mut sel,
            &mut |ui, row, col, rect, _| {
                let r = &rows[view.data(row)];
                match ids[col].as_str() {
                    "pad" => table::cell_text(ui, rect, &r.number, ui_kit::pal::TEXT),
                    "net" => {
                        let mut c = table::cell_ui(ui, rect);
                        let mut net = f.pad_nets.iter().find(|(p, _)| *p == r.number).map_or(NetId::NONE, |(_, n)| *n);
                        let cur = nets.iter().find(|(id, _)| *id == net).map_or("No Net", |(_, n)| n.as_str());
                        table::cell_combo(&mut c, ("fp_tab_pad_net", r.number.as_str()), cur, |ui| {
                            let mut edited = ui.selectable_value(&mut net, NetId::NONE, "No Net").changed();
                            for (id, n) in nets {
                                edited |= ui.selectable_value(&mut net, *id, n.as_str()).changed();
                            }
                            if edited {
                                f.pad_nets.retain(|(p, _)| *p != r.number);
                                if !net.is_none() {
                                    f.pad_nets.push((r.number.clone(), net));
                                }
                                changed = true;
                            }
                        });
                    }
                    "layer" => table::cell_text(ui, rect, r.layer, ui_kit::pal::TEXT),
                    _ => table::cell_text(ui, rect, &r.shape, ui_kit::pal::TEXT),
                }
            },
            &mut |_, _| {},
        )
    });
    view.finish(ui.ctx(), "fp_pads", clicked);
    table::columns_release(ui, Id::new("fp_pads_cols_dirty"), state != before);
    cols.insert("fp_pads".to_string(), state);
    changed
}

/// A text row with the eye after the field (the schematic part's Designator / Comment rows): the field less room for
/// the eye, then the eye showing `shown`; a click calls `set` with the other value. True when something changed.
fn text_eye_row(ui: &mut Ui, label: &str, text: &mut String, shown: bool, set: impl FnOnce(bool)) -> bool {
    ui_kit::prop_row(ui, label, |ui| {
        let w = ui.available_width() - ui_kit::TOGGLE_SIZE - 2.0 * ui.spacing().item_spacing.x - 8.0;
        let mut changed = ui.add(egui::TextEdit::singleline(text).desired_width(w)).changed();
        let mut on = shown;
        if ui_kit::eye_toggle(ui, &mut on) {
            set(on);
            changed = true;
        }
        changed
    })
}

/// Properties of the placed component `i`. `disp` is the display origin (`origin::display_origin`),
/// `mm` the units. Returns true when something changed.
pub fn properties_ui(
    ui: &mut Ui,
    pcb: &mut Pcb,
    i: usize,
    mm: bool,
    disp: Pt,
    st: &mut PcbState,
    cols: &mut std::collections::HashMap<String, table::ColumnSet>,
) -> bool {
    crate::app::similar_section::board_section(ui, pcb, Some(i), None, crate::pcb::PcbSel::Fp(i));
    if i >= pcb.footprints.len() {
        return false;
    }
    // Read everything from the definition before the placed footprint is borrowed mutably.
    let (pad_numbers, area, description, params, pad_rows) = {
        let f = &pcb.footprints[i];
        let d = pcb.def_of(f);
        // One row per pad number (shared numbers, e.g. several "SH" pads, share a net and get one row).
        let mut seen = std::collections::HashSet::new();
        let pad_rows: Vec<PadRow> = d.map_or(vec![], |d| {
            d.pads
                .iter()
                .filter(|p| seen.insert(p.number.clone()))
                .map(|p| PadRow {
                    number: p.number.clone(),
                    layer: pad_layer_name(p.layers),
                    shape: format!("{} {:.2} x {:.2} mm", super::props_pad::shape_name(p.shape), p.size[0].mm(), p.size[1].mm()),
                })
                .collect()
        });
        (
            d.map_or(vec![], |d| d.pads.iter().map(|p| p.number.clone()).collect::<Vec<String>>()),
            courtyard_area_mm2(d),
            d.map_or(String::new(), |d| d.description.clone()),
            parameters(f, d),
            pad_rows,
        )
    };
    let mut nets: Vec<(NetId, String)> = pcb.nets.iter().map(|n| (n.id, n.name.clone())).collect();
    nets.sort_by(|a, b| a.1.cmp(&b.1));
    let sel_designators = replace_designators(pcb, st, i);
    // Read-only figures of §6 taken before the placed footprint is borrowed mutably.
    let class_rows = super::props_classes::rows(pcb, super::props_classes::ClassOf::Component(i));
    let uid = pcb.footprints[i].uid;
    let room = pcb.rooms.iter().find(|r| r.components.contains(&uid)).map(|r| r.name.clone());
    let preview_def = pcb.def_of(&pcb.footprints[i]).cloned();
    let body_height = preview_def.as_ref().and_then(|d| d.bodies.first()).map(|b| b.height.mm64());
    let f = &mut pcb.footprints[i];
    let mut changed = false;

    ui.horizontal(|ui| {
        ui.label(ui_kit::bold_text("Component"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.weak(f.footprint.as_str()));
    });
    ui.separator();
    let mut tab = ui.data(|d| d.get_temp::<usize>(Id::new(TAB_KEY))).unwrap_or(0);
    ui_kit::dock_tabs(ui, &["General", "Parameters", "Pads"], &mut tab);
    ui.data_mut(|d| d.insert_temp(Id::new(TAB_KEY), tab));
    if tab == 1 {
        // Name and Value: the columns can be resized and moved (the same table options as the others).
        let defs = [
            table::ColumnDef::new("name", "Name", true, 180.0),
            table::ColumnDef::new("value", "Value", true, 220.0),
        ];
        let before = table::table_state(cols, "fp_params").clone();
        let mut state = std::mem::take(table::table_state(cols, "fp_params"));
        let ids = state.visible_ids(&defs);
        let view = table::ListOrder::new(ui.ctx(), "fp_params", &ids, params.len(), &["name", "value"], |i, c| {
            table::SortVal::Text(if c == "name" { params[i].0.to_string() } else { params[i].1.to_string() })
        });
        let mut clicked: Option<usize> = None;
        let mut sel = None;
        let table = view.apply(table::Table::new("fp_params", &[]).not_selectable().columns(&mut state, &defs), &mut clicked);
        crate::ui_kit::in_form(ui, |ui| {
            table.show(
                ui,
                params.len(),
                &mut sel,
                &mut |ui, row, col, rect, _| {
                    let (name, value) = &params[view.data(row)];
                    table::cell_text(ui, rect, if ids[col] == "name" { name } else { value.as_str() }, ui_kit::pal::TEXT);
                },
                &mut |_, _| {},
            )
        });
        view.finish(ui.ctx(), "fp_params", clicked);
        table::columns_release(ui, Id::new("fp_params_cols_dirty"), state != before);
        cols.insert("fp_params".to_string(), state);
        return false;
    }
    if tab == 2 {
        return pads_tab(ui, f, &pad_rows, &nets, cols);
    }

    if section_mem(ui, "Component › Location", "Location") {
        let locked = f.locked;
        // Absolute X/Y in the display origin's frame, shown in mm or mil; an edited axis is written back alone.
        let (ux, uy) = to_display(f.pos, disp);
        let (ux, uy) = if mm {
            (ux as f32, uy as f32)
        } else {
            ((ux / 0.0254) as f32, (uy / 0.0254) as f32)
        };
        ui.add_enabled_ui(!locked, |ui| {
            let (suffix, decimals) = if mm { (" mm", 3) } else { (" mil", 1) };
            let (nx, ny) = mixed::xy_row(ui, "fp_xy", "(X/Y)", Some(ux), Some(uy), suffix, decimals);
            if let Some(x) = nx {
                f.pos[0] = disp[0] + crate::units::Nm::from_mm_f32(if mm { x } else { x * 0.0254 });
                changed = true;
            }
            if let Some(y) = ny {
                f.pos[1] = disp[1] - crate::units::Nm::from_mm_f32(if mm { y } else { y * 0.0254 });
                changed = true;
            }
            ui_kit::prop_row(ui, "Rotation", |ui| {
                if let Some(r) = mixed::MixedF32::new("fp_rot", Some(f.rot_deg)).suffix("\u{00B0}").decimals(1).show(ui) {
                    f.rot_deg = normalise_rot(r);
                    changed = true;
                }
            });
            // A locked component is not flipped: its side is greyed like its position and rotation.
            ui_kit::prop_row(ui, "Side", |ui| {
                let cur = if f.bottom { "Bottom" } else { "Top" };
                crate::ui_kit::combo(ui, "fp_side", cur, crate::ui_kit::ComboW::Medium, |ui| {
                    let mut bottom = f.bottom;
                    let a = ui.selectable_value(&mut bottom, false, "Top").changed();
                    let b = ui.selectable_value(&mut bottom, true, "Bottom").changed();
                    if a || b {
                        f.bottom = bottom;
                        changed = true;
                    }
                });
            });
        });
        changed |= ui_kit::lock_row(ui, &mut f.locked);
    }

    // A test point from the schematic: its side, shape and size.
    if let Some(spec) = crate::model::test_point::TpSpec::parse(&f.footprint) {
        changed |= super::props_test_point::section(ui, f, spec, mm, &mut st.fp_pick);
    }

    if section_mem(ui, "Component › Properties", "Properties") {
        // The eyes show / hide this component's designator and comment on the board (as a schematic part's).
        let def_shows = preview_def.as_ref().is_none_or(|d| d.show_designator);
        changed |= text_eye_row(ui, "Designator", &mut f.designator, f.show_designator.unwrap_or(def_shows), |on| {
            f.show_designator = Some(on)
        });
        let shown = !f.hide_comment;
        let mut hide = None;
        changed |= text_eye_row(ui, "Comment", &mut f.comment, shown, |on| hide = Some(!on));
        if let Some(h) = hide {
            f.hide_comment = h;
        }
        ui_kit::prop_row(ui, "Description", |ui| {
            let mut d = description.clone();
            ui.add_enabled(false, egui::TextEdit::multiline(&mut d).desired_rows(2).desired_width(ui_kit::FORM_VALUE_W))
                .on_hover_text("The description comes from the footprint definition");
        });
        // The BOM type lives on the linked schematic part: the combo sets it there (the app does the write).
        // The BOM type lives on the linked schematic part: the combo sets it there (the app does the write).
        let bom_type = st.fp_bom_type;
        ui_kit::prop_row(ui, "Type", |ui| {
            let cur = bom_type.unwrap_or_default();
            let mut ty = cur;
            ui.add_enabled_ui(bom_type.is_some(), |ui| {
                crate::ui_kit::combo(ui, "fp_bom_type", ty.label(), crate::ui_kit::ComboW::Medium, |ui| {
                    for t in PartType::ALL {
                        ui.selectable_value(&mut ty, t, t.label());
                    }
                });
            })
            .response
            .on_disabled_hover_text("Not linked to a schematic part: the type is kept on the schematic part");
            if bom_type.is_some() && ty != cur {
                st.fp_type_pick = Some((f.uid, ty));
            }
        });
        // The library component the footprint comes from; "..." opens Replace Component for the selection.
        ui_kit::prop_row(ui, "Design Item ID", |ui| {
            let name = if f.component.is_empty() { "-" } else { f.component.as_str() };
            // The name box takes the value column less the "..." button and its gap.
            // Field 136 px (its frame adds 8), gap 4, "..." button 28 px: 176 px together, inside the 180 px column.
            ui.spacing_mut().item_spacing.x = 4.0;
            crate::sheet::props_part::read_field(ui, name, 136.0);
            if ui
                .add(egui::Button::new("...").min_size(egui::vec2(26.0, 20.0)))
                .on_hover_text("Replace Component")
                .clicked()
            {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(Id::new(crate::sheet::props_part::REPLACE_REQ), sel_designators.clone()));
            }
        });
        // The State of the linked part in the active variant (Fitted / Not Fitted / Alternate Part).
        variant_rows(ui, &st.part_feed, &mut st.part_req);
        // Library status of the component, right after the Design Item Id.
        if st.lib_row.as_ref().is_some_and(|row| crate::app::libsync_ui::row_ui(ui, row)) {
            st.lib_update = true;
        }
    }

    if section_mem(ui, "Component › Footprint", "Footprint") {
        // Several footprints (the library component has them): a combo to switch the board; one: its name, read only.
        let (choices, fp_pick) = (&st.fp_choices, &mut st.fp_pick);
        ui_kit::prop_row(ui, "Footprint Name", |ui| {
            if choices.len() > 1 {
                let cur = f.footprint.clone();
                crate::ui_kit::combo(ui, "fp_name_choice", cur.as_str(), crate::ui_kit::ComboW::Medium, |ui| {
                    for name in choices {
                        if ui.selectable_label(*name == cur, name.as_str()).clicked() && *name != cur {
                            *fp_pick = Some((f.uid, name.clone()));
                        }
                    }
                });
            } else {
                // The field's frame adds 8 px to its width: the box fills the 180 px column exactly.
                let w = ui.available_width() - 8.0;
                crate::sheet::props_part::read_field(ui, f.footprint.as_str(), w);
            }
        });
        ui_kit::prop_row(ui, "Library", |ui| {
            ui.label(egui::RichText::new(if f.component.is_empty() { "-" } else { f.component.as_str() }).color(ui_kit::pal::WEAK))
        });
        ui_kit::prop_row(ui, "Pads", |ui| {
            ui.label(egui::RichText::new(pad_numbers.len().to_string()).color(ui_kit::pal::WEAK))
        });
        ui_kit::prop_row(ui, "Area", |ui| {
            ui.label(egui::RichText::new(format!("{area:.2} sq.mm")).color(ui_kit::pal::WEAK))
        });
        ui_kit::prop_row(ui, "Height", |ui| {
            let h = body_height.map_or("-".to_string(), |h| format!("{h:.2} mm"));
            ui.label(egui::RichText::new(h).color(ui_kit::pal::WEAK));
        });
        // Preview: the footprint definition, 180 x 120 px.
        if let Some(def) = &preview_def {
            let rect = ui_kit::centered_rect(ui, egui::vec2(180.0, 120.0));
            super::fp_preview::paint_footprint(&ui.painter_at(rect), rect, def);
        }
        // Edit in Footprint: the footprint's definition in the library editor (as Edit in Library of a schematic part).
        ui.vertical_centered(|ui| {
            let r = ui.add_enabled(!f.footprint.is_empty(), egui::Button::new("Edit in Footprint"));
            if r.on_disabled_hover_text("The component has no footprint").clicked() {
                st.part_req.edit_fp = Some(f.footprint.clone());
            }
        });
    }

    if section_mem(ui, "Component › Schematic link", "Schematic link") {
        ui_kit::prop_row(ui, "Part", |ui| {
            if f.sch_uid == 0 {
                ui.weak("Not linked");
            } else {
                ui.label(format!("uid {}", f.sch_uid));
            }
        });
        // The sheet name is in the schematic, which the board panel does not see: shown as "-".
        ui_kit::prop_row(ui, "Sheet", |ui| ui.label(egui::RichText::new("-").color(ui_kit::pal::WEAK)));
    }

    if section_mem(ui, "Component › Classes & Room", "Classes & Room") {
        props_classes_table(ui, &class_rows);
        ui_kit::prop_row(ui, "Room", |ui| match &room {
            Some(name) => ui.label(egui::RichText::new(name.as_str()).color(ui_kit::pal::WEAK)),
            None => ui.label(egui::RichText::new("-").color(ui_kit::pal::WEAK)),
        });
    }

    if section_mem(ui, "Component › 3D", "3D") {
        // The 3D body opacity edits every 3D body of the footprint definition this board uses (one undo step).
        let n_bodies = pcb_bodies_len(&preview_def);
        let mut opacity = preview_def
            .as_ref()
            .and_then(|d| d.bodies.first())
            .map_or(100.0_f64, |b| b.alpha as f64 / 255.0 * 100.0);
        let o_changed = ui_kit::prop_row(ui, "3D Body Opacity", |ui| {
            ui.add_enabled(
                n_bodies > 0,
                egui::DragValue::new(&mut opacity).speed(1.0).range(0.0..=100.0).max_decimals(0).suffix("%"),
            )
            .changed()
        });
        if o_changed && n_bodies > 0 {
            if let Some(d) = pcb.fp_defs.get_mut(&f.footprint) {
                for b in &mut d.bodies {
                    b.alpha = (opacity / 100.0 * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
            changed = true;
        }
    }

    if section_mem(ui, "Component › Designator Text", "Designator Text") {
        changed |= super::text_style::designator_ui(ui, pcb, i, mm);
    }

    changed
}

/// One symbol pin that lands on a pad of the selected footprint: the pad number, the pin name and its electrical type.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkedPin {
    pub pad: String,
    pub name: String,
    pub etype: String,
}

/// A component's pin map for one footprint: (footprint name, symbol pin -> pad).
type PinMap = (String, Vec<(String, String)>);

/// The active variant of a project: (name, not fitted designators, alternates as (designator, name)).
pub type VariantState = (String, Vec<String>, Vec<(String, String)>);

/// What the app feeds the board Properties for the selected footprint each frame: the schematic part it is linked
/// to, the active variant's state of that part, and the symbol pins on the pads of its footprint.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartFeed {
    /// Designator of the linked schematic part ("" = not linked).
    pub designator: String,
    /// The active variant: (name, not fitted designators, alternates as (designator, name)). None = no variant.
    pub variant: Option<VariantState>,
    /// The pins of the linked symbol that sit on the pads of the selected footprint.
    pub pad_pins: Vec<LinkedPin>,
}

/// The State a Variant row picks for a linked part: Fitted or Not Fitted, or an Alternate Part (its name, None = none).
#[derive(Clone, Debug, PartialEq)]
pub enum VariantPick {
    Fit(bool),
    Alt(Option<String>),
}

/// What the board Properties ask the app for: a footprint to open in the library editor, or a variant change
/// (variant name, designator, pick).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartReq {
    pub edit_fp: Option<String>,
    pub variant: Option<(String, String, VariantPick)>,
}

/// The pins of `sym` that land on a pad of `footprint`, through the component's pin maps (`library::pad_in`, the one
/// resolver the netlist uses). A pin with no pad (an unmapped pin) is left out.
pub fn linked_pins(sym: &SymbolDef, pin_maps: &[PinMap], default_map: &[(String, String)], footprint: &str) -> Vec<LinkedPin> {
    sym.pins
        .iter()
        .filter_map(|p| {
            let pad = crate::library::pad_in(pin_maps, default_map, &p.number, footprint)?;
            Some(LinkedPin {
                pad: pad.to_string(),
                name: p.name.clone(),
                etype: crate::netlist::erc::type_name(p.ptype).to_string(),
            })
        })
        .collect()
}

/// The pin name and electrical type on pad `number`; "—" for both when no pin is linked to it, "—" for an unnamed pin.
pub fn pin_of_pad<'a>(pins: &'a [LinkedPin], number: &str) -> (&'a str, &'a str) {
    pins.iter()
        .find(|p| p.pad == number)
        .map_or(("—", "—"), |p| (if p.name.is_empty() { "—" } else { p.name.as_str() }, p.etype.as_str()))
}

/// The part feed of the selected object `sel` of board `pcb`, read from the workspace: project `pi` (its sheets
/// hold the linked schematic part and its symbol) and the library `lib` (the component's pin maps). The linked part
/// is found by `Footprint.sch_uid`, else by designator (as the Footprint combo does). Empty unless a footprint is selected.
pub fn part_feed(ws: &Workspace, pi: Option<usize>, lib: &crate::library::Library, pcb: &Pcb, sel: PcbSel) -> PartFeed {
    let PcbSel::Fp(i) = sel else { return PartFeed::default() };
    let Some(f) = pcb.footprints.get(i) else { return PartFeed::default() };
    let Some(project) = pi.and_then(|pi| ws.projects.get(pi)) else {
        return PartFeed::default();
    };
    let sheets: Vec<&Sheet> = project
        .docs
        .iter()
        .filter_map(|d| match &d.kind {
            DocKind::Sheet(s) => Some(&**s),
            _ => None,
        })
        .collect();
    let all = || sheets.iter().flat_map(|s| s.parts.iter().map(move |p| (*s, p)));
    let hit = all()
        .find(|(_, p)| f.sch_uid != 0 && p.uid == f.sch_uid)
        .or_else(|| all().find(|(_, p)| p.designator == f.designator));
    let mut feed = PartFeed::default();
    if let Some((sheet, part)) = hit {
        feed.designator = part.designator.clone();
        if let Some(sym) = sheet.symbols.get(&part.symbol) {
            let lib_c = crate::project::lookup::component(Some(project), lib, &part.component);
            let none: (&[PinMap], &[(String, String)]) = (&[], &[]);
            let (pin_maps, default_map) = lib_c.as_ref().map_or(none, |c| (&c.pin_maps[..], &c.pin_map[..]));
            feed.pad_pins = linked_pins(sym, pin_maps, default_map, &f.footprint);
        }
    }
    feed.variant = project.current_variant_def().map(|v| -> VariantState {
        (
            v.name.clone(),
            v.items.iter().filter(|i| !i.fitted).map(|i| i.designator.clone()).collect(),
            v.alternates.clone(),
        )
    });
    feed
}

/// The Variant row of a board component: the State of its linked part in the active variant (Fitted, Not Fitted or
/// Alternate Part) and, for an Alternate Part, its name. A change is written to `req`. Greyed out without a variant.
pub fn variant_rows(ui: &mut Ui, feed: &PartFeed, req: &mut PartReq) {
    use crate::sheet::props_part_variant::{states_of, VState};
    let Some((name, not_fitted, alternates)) = feed.variant.as_ref().filter(|_| !feed.designator.is_empty()) else {
        ui_kit::prop_row(ui, "Variant", |ui| {
            ui.add_enabled_ui(false, |ui| ui.label(if feed.designator.is_empty() { "Not linked" } else { "No variants" }));
        });
        return;
    };
    let states = states_of(std::slice::from_ref(&feed.designator), not_fitted, alternates);
    let cur = states.first().copied();
    let opts = vec![
        (VState::Fitted, "Fitted".to_string()),
        (VState::NotFitted, "Not Fitted".to_string()),
        (VState::Alternate, "Alternate Part".to_string()),
    ];
    let mut picked = None;
    ui_kit::prop_row(ui, "Variant", |ui| {
        picked = mixed::MixedChoice::new("pcb_part_var", cur, &opts).show(ui);
    });
    match picked {
        Some(VState::Fitted) => req.variant = Some((name.clone(), feed.designator.clone(), VariantPick::Fit(true))),
        Some(VState::NotFitted) => req.variant = Some((name.clone(), feed.designator.clone(), VariantPick::Fit(false))),
        Some(VState::Alternate) | None => {}
    }
    if cur == Some(VState::Alternate) {
        let mut text = alternates.iter().find(|(d, _)| *d == feed.designator).map_or(String::new(), |(_, a)| a.clone());
        ui_kit::prop_row(ui, "Alternate Part", |ui| {
            let w = ui.available_width();
            let r = ui.add(egui::TextEdit::singleline(&mut text).hint_text(mixed::MIXED).desired_width(w));
            if r.changed() {
                req.variant = Some((name.clone(), feed.designator.clone(), VariantPick::Alt(Some(text.clone()))));
            }
        });
    }
}

#[cfg(test)]
mod part_feed_tests {
    use super::*;

    fn sym(pins: &[(&str, &str, PinType)]) -> SymbolDef {
        let mut s = crate::model::builtin_symbols().into_iter().next().expect("a built-in symbol");
        let base = s.pins[0].clone();
        s.pins = pins
            .iter()
            .map(|(n, name, t)| PinDef {
                number: n.to_string(),
                name: name.to_string(),
                ptype: *t,
                ..base.clone()
            })
            .collect();
        s
    }

    #[test]
    fn pin_on_pad_gives_name_and_type_and_a_pad_without_pin_gives_dashes() {
        let s = sym(&[("1", "VCC", PinType::Power), ("2", "OUT", PinType::Output)]);
        let pins = linked_pins(&s, &[], &[], "SOT-23");
        assert_eq!(pin_of_pad(&pins, "1"), ("VCC", "Power"));
        assert_eq!(pin_of_pad(&pins, "2"), ("OUT", "Output"));
        assert_eq!(pin_of_pad(&pins, "9"), ("—", "—"), "no pin on pad 9");
    }

    #[test]
    fn pin_maps_move_a_pin_to_another_pad_and_an_empty_entry_unlinks_it() {
        let s = sym(&[("A", "GND", PinType::Passive), ("B", "NC", PinType::Passive)]);
        // Default map: A goes to pad 5; an empty B entry means pad B (the pin's own number).
        let default = vec![("A".to_string(), "5".to_string()), ("B".to_string(), String::new())];
        let pins = linked_pins(&s, &[], &default, "DFN");
        assert_eq!(pin_of_pad(&pins, "5"), ("GND", "Passive"));
        assert_eq!(pin_of_pad(&pins, "B"), ("NC", "Passive"));
        // A footprint with its own map wins over the default: B is unmapped there (no pad), A keeps its number.
        let own = vec![("B".to_string(), String::new())];
        let pins = linked_pins(&s, &[("QFN".to_string(), own)], &default, "QFN");
        assert_eq!(pins.len(), 1, "B is unmapped: no pad");
        assert_eq!(pin_of_pad(&pins, "A"), ("GND", "Passive"));
        assert_eq!(pin_of_pad(&pins, "B"), ("—", "—"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Nm;

    mod toggles {
        use super::*;
        use crate::ui_kit::{test_drive, toggle_rects};

        /// The demo board, its first footprint's definition carrying a `.Value` text on the top overlay.
        fn board() -> Pcb {
            let mut pcb = crate::model::demo_pcb_with_nets();
            let name = pcb.footprints[0].footprint.clone();
            let def = pcb.fp_defs.get_mut(&name).expect("the demo footprint has a definition");
            def.show_designator = true;
            def.texts.push(FpText {
                layer: Layer::TopOverlay,
                pos: [Nm::ZERO; 2],
                text: ".Value".into(),
                height: Nm::from_mm(1.0),
                rot_deg: 0.0,
                style: None,
            });
            pcb.footprints[0].comment = "10k".into();
            pcb.footprints[0].bottom = false;
            pcb
        }

        fn comments_on_top(pcb: &Pcb) -> usize {
            crate::pcb::fp_texts::on_layer(pcb, Layer::TopOverlay)
                .iter()
                .filter(|t| t.text == "10k")
                .count()
        }

        #[test]
        fn the_component_padlock_locks_and_the_eyes_hide_the_designator_and_the_comment_on_the_board() {
            let ctx = test_drive::ctx();
            let mut pcb = board();
            let mut st = PcbState::new();
            let mut cols = std::collections::HashMap::new();
            let def = pcb.def_of(&pcb.footprints[0]).unwrap().clone();
            assert!(crate::pcb::text_style::designator_plate(&pcb.footprints[0], &def).is_some(), "drawn before");
            assert_eq!(comments_on_top(&pcb), 1, "the comment is drawn before");
            let mut f = |ui: &mut Ui| {
                properties_ui(ui, &mut pcb, 0, true, [Nm::ZERO; 2], &mut st, &mut cols);
            };
            test_drive::run(&ctx, vec![], &mut f);
            let lock = toggle_rects(&ctx, "lock")[0];
            let eyes = toggle_rects(&ctx, "eye");
            assert_eq!(eyes.len(), 2, "Designator and Comment have an eye");
            test_drive::click(&ctx, lock.center(), &mut f);
            test_drive::click(&ctx, eyes[0].center(), &mut f);
            test_drive::click(&ctx, eyes[1].center(), &mut f);
            drop(f);
            let fp = &pcb.footprints[0];
            assert!(fp.locked, "the padlock locked the component");
            assert_eq!(fp.show_designator, Some(false));
            assert!(fp.hide_comment);
            assert!(
                crate::pcb::text_style::designator_plate(fp, &def).is_none(),
                "the drawing (2D, 3D, silk) skips the designator"
            );
            assert_eq!(comments_on_top(&pcb), 0, "and the comment text");
            assert!(pcb.def_of(&pcb.footprints[0]).unwrap().show_designator, "the definition is not changed");
        }
    }

    fn def(w: f64, h: f64) -> FootprintDef {
        FootprintDef {
            layers: Default::default(),
            courtyard: [[Nm::ZERO, Nm::ZERO], [Nm::from_mm(w), Nm::from_mm(h)]],
            description: "QFN".into(),
            ..Default::default()
        }
    }

    #[test]
    fn courtyard_area_is_the_box_in_square_mm() {
        assert!((courtyard_area_mm2(Some(&def(7.8, 7.8))) - 60.84).abs() < 1e-6);
        assert_eq!(courtyard_area_mm2(None), 0.0);
    }

    #[test]
    fn rotation_is_kept_in_0_to_360() {
        assert_eq!(normalise_rot(-90.0), 270.0);
        assert_eq!(normalise_rot(450.0), 90.0);
        assert_eq!(normalise_rot(0.0), 0.0);
    }

    #[test]
    fn design_item_replace_takes_every_selected_designator() {
        let mut pcb = Pcb::default();
        for (uid, des) in [(1, "R1"), (2, "R2"), (3, "C1")] {
            pcb.footprints.push(Footprint {
                pad_connect: vec![],
                pad_classes: vec![],
                uid,
                footprint: "R0603".into(),
                designator: des.into(),
                comment: String::new(),
                pos: [Nm::ZERO; 2],
                rot_deg: 0.0,
                bottom: false,
                component: "RES".into(),
                locked: false,
                pad_nets: vec![],
                sch_uid: 0,
                designator_style: None,
                designator_offset: None,
                designator_rot: 0.0,
                show_designator: None,
                hide_comment: false,
            });
        }
        let mut st = PcbState::new();
        // One footprint selected: its designator alone.
        st.sel = PcbSel::Fp(0);
        assert_eq!(replace_designators(&pcb, &st, 0), vec!["R1"]);
        // Several selected: all of them, the primary included, the other kinds of object left out.
        st.multi = vec![PcbSel::Fp(0), PcbSel::Fp(2), PcbSel::Fp(7)];
        assert_eq!(replace_designators(&pcb, &st, 0), vec!["R1", "C1"]);
        // Nothing selected: the component shown.
        st.sel = PcbSel::None;
        st.multi.clear();
        assert_eq!(replace_designators(&pcb, &st, 1), vec!["R2"]);
    }

    #[test]
    fn parameters_list_the_placed_values_and_dash_the_empty_ones() {
        let f = Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 7,
            footprint: "R0603".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: [Nm::ZERO; 2],
            rot_deg: 0.0,
            bottom: true,
            component: String::new(),
            locked: true,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        };
        let rows = parameters(&f, Some(&def(1.0, 1.0)));
        let get = |k: &str| rows.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone()).unwrap();
        assert_eq!(get("Designator"), "R1");
        assert_eq!(get("Comment"), "-");
        assert_eq!(get("Layer"), "Bottom Layer");
        assert_eq!(get("Locked"), "Yes");
        assert_eq!(get("Description"), "QFN");
    }
}
