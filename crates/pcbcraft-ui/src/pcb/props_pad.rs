//! Properties of one pad: the Pad rows of the reference Properties panel (Net Information, Properties,
//! Pad Stack with its COPPER, HOLE, PASTE and SOLDER tables).
//!
//! Pad geometry lives in the footprint definition, shared by every component that uses it, so an
//! edit here changes all of them (the panel says how many). The net of a pad belongs to the
//! component and is set on that component only.

use super::geom::pads_world;
use super::origin;
use super::props_classes::{self, ClassOf};
use super::props_track::{net_combo, net_options, NetOpts};
use super::{PcbSel, PcbState};
use crate::model::*;
use crate::ui_kit;
use crate::ui_kit::section_mem;
use crate::units::Nm;
use eframe::egui::{self, Ui};

/// The pad `k` of the component `fi` when the Pad panel applies: that pad is the only selected
/// object (`PcbSel::Pad`; several pads take the multi form, `props_multi`).
pub fn selected(st: &PcbState, pcb: &Pcb) -> Option<(usize, usize)> {
    let PcbSel::Pad(fi, k) = st.sel else { return None };
    if super::selection::selected(st).len() != 1 {
        return None;
    }
    let def = pcb.def_of(pcb.footprints.get(fi)?)?;
    (k < def.pads.len()).then_some((fi, k))
}

/// Finds the pad `num` of the component designated `des`: (component index, pad index).
#[cfg(test)]
pub fn find_pad(pcb: &Pcb, des: &str, num: &str) -> Result<(usize, usize), String> {
    let fi = pcb
        .footprints
        .iter()
        .position(|f| f.designator == des)
        .ok_or_else(|| format!("no component {des}"))?;
    let def = pcb.def_of(&pcb.footprints[fi]).ok_or_else(|| format!("{des} has no footprint definition"))?;
    let k = def.pads.iter().position(|p| p.number == num).ok_or_else(|| format!("{des} has no pad {num}"))?;
    Ok((fi, k))
}

/// Sets the net of pad `number` on one component (the component's own pad net list).
fn set_pad_net(f: &mut Footprint, number: &str, net: NetId) {
    f.pad_nets.retain(|(p, _)| p != number);
    if net != NetId::NONE {
        f.pad_nets.push((number.to_string(), net));
    }
}

/// Pad shape kinds the shape combo offers. A custom outline is drawn in the footprint editor only, so
/// it is named here but not offered.
fn shape_kinds() -> [(&'static str, PadShape); 3] {
    [("Round", PadShape::Round), ("Rectangle", PadShape::Rect), ("Slot", PadShape::Slot)]
}

fn same_kind(a: PadShape, b: PadShape) -> bool {
    std::mem::discriminant(&a) == std::mem::discriminant(&b)
}

pub(super) fn shape_name(s: PadShape) -> &'static str {
    if s == PadShape::Custom {
        return "Custom";
    }
    shape_kinds().iter().find(|(_, k)| same_kind(*k, s)).map_or("Round", |(n, _)| n)
}

/// Layer choices of a pad: the side it sits on.
const SIDES: [(PadLayers, &str); 3] = [
    (PadLayers::Top, "Top Layer"),
    (PadLayers::Bottom, "Bottom Layer"),
    (PadLayers::Through, "Multi-Layer"),
];

fn side_name(l: PadLayers) -> &'static str {
    SIDES.iter().find(|(x, _)| *x == l).map_or("Multi-Layer", |(_, n)| n)
}

/// Sets (or clears) the test point of pad `number` on component `des`, on the top or the bottom side.
fn set_test_point(tps: &mut Vec<TestPoint>, des: &str, number: &str, bottom: bool, on: bool) {
    tps.retain(|t| !(t.designator == des && t.pad == number && t.bottom == bottom));
    if on {
        tps.push(TestPoint {
            designator: des.to_string(),
            pad: number.to_string(),
            bottom,
        });
    }
}

/// A read-only value row: the value in the weak colour.
fn read_row(ui: &mut Ui, label: &str, text: &str) {
    ui_kit::prop_row(ui, label, |ui| {
        ui.label(egui::RichText::new(text).color(ui_kit::pal::WEAK));
    });
}

/// Pad thumbnail (180 x 120 px, centred): the copper shape, the hole, and the mask and paste outlines around it.
fn thumbnail(ui: &mut Ui, pad: &PadDef, copper: egui::Color32) {
    let rect = ui_kit::centered_rect(ui, egui::vec2(180.0, 120.0));
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 2.0, ui_kit::pal::FIELD);
    let (w, h) = (pad.size[0].mm(), pad.size[1].mm());
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let grow = pad.mask_expansion.mm().max(pad.paste_expansion.map_or(0.0, |e| e.mm())).max(0.0);
    let s = ((rect.width() - 16.0) / (w + 2.0 * grow)).min((rect.height() - 16.0) / (h + 2.0 * grow));
    let c = rect.center();
    let half = egui::vec2(w / 2.0 * s, h / 2.0 * s);
    let r = (pad.corner_radius.mm() * s).min(half.min_elem());
    match pad.shape {
        PadShape::Round => {
            p.circle_filled(c, half.min_elem(), copper);
        }
        _ => {
            p.rect_filled(egui::Rect::from_center_size(c, half * 2.0), r, copper);
        }
    }
    if pad.hole.mm() > 0.0 {
        p.circle_filled(c, pad.hole.mm() * s / 2.0, super::draw2d::PAD_HOLE);
    }
    let mask = egui::Rect::from_center_size(c, (half + egui::vec2(pad.mask_expansion.mm() * s, pad.mask_expansion.mm() * s)) * 2.0);
    p.rect_stroke(mask, r, egui::Stroke::new(1.0_f32, ui_kit::pal::WEAK), egui::StrokeKind::Outside);
    if pad.paste {
        let e = pad.paste_expansion.unwrap_or(Nm::ZERO).mm() * s;
        let paste = egui::Rect::from_center_size(c, (half + egui::vec2(e, e)) * 2.0);
        p.rect_stroke(paste, r, egui::Stroke::new(1.0_f32, ui_kit::pal::TEXT), egui::StrokeKind::Outside);
    }
}

/// The Properties panel for pad `k` of component `fi`: Location, Properties,
/// Net Information, Pad Stack, Mask & Paste and Connection. Pad geometry is read only here: it is changed in the
/// footprint definition. Returns true when the board changed.
pub fn form(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState, fi: usize, k: usize, mm: bool) -> bool {
    crate::app::similar_section::board_section(ui, pcb, None, Some(crate::model::BoardItem::Pad { fp: fi, pad: k }), crate::pcb::PcbSel::Fp(fi));
    let fp = pcb.footprints[fi].clone();
    let Some(def) = pcb.def_of(&fp).cloned() else { return false };
    let Some(pad) = def.pads.get(k).cloned() else { return false };
    let number = pad.number.clone();
    let des = fp.designator.clone();
    let mut changed = false;
    let net_now = fp.pad_nets.iter().find(|(p, _)| *p == number).map_or(NetId::NONE, |(_, n)| *n);
    let opts: NetOpts = net_options(pcb);
    let disp = origin::display_origin(pcb);
    let world = pads_world(pcb, &fp).get(k).copied();
    let copper = st.color(Layer::Top);

    ui.horizontal(|ui| {
        ui.label(ui_kit::bold_text("Pad"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.weak(format!("{des}-{number}"));
        });
    });
    ui.separator();

    if section_mem(ui, "Pad › Location", "Location") {
        if let Some(w) = world {
            let (x, y) = super::props_component::to_display(crate::units::pt_from_mm_f32([w.x, w.y]), disp);
            ui_kit::prop_row(ui, "(X/Y)", |ui| {
                ui.label(egui::RichText::new(format!("X {}", crate::units::len_label(x, mm))).color(ui_kit::pal::WEAK));
                ui.label(egui::RichText::new(format!("Y {}", crate::units::len_label(y, mm))).color(ui_kit::pal::WEAK));
            });
        }
        read_row(ui, "Rotation", &format!("{:.1}\u{00B0}", (fp.rot_deg + pad.rot_deg).rem_euclid(360.0)));
    }

    if section_mem(ui, "Pad › Properties", "Properties") {
        read_row(ui, "Designator", &format!("{des}-{number}"));
        ui_kit::prop_row(ui, "Component", |ui| {
            if ui.link(des.as_str()).on_hover_text("Select the component").clicked() {
                super::selection::select_list(st, vec![PcbSel::Fp(fi)]);
            }
        });
        read_row(ui, "Layer", side_name(pad.layers));
    }

    if section_mem(ui, "Pad › Net Information", "Net Information") {
        ui_kit::prop_row(ui, "Net", |ui| {
            if let Some(n) = net_combo(ui, "pad_net", Some(net_now), &opts) {
                set_pad_net(&mut pcb.footprints[fi], &number, n);
                changed = true;
            }
        });
        // The schematic pin linked to this pad (the app feeds the linked part's pins each frame; "—" when none).
        let (pin_name, pin_type) = {
            let (n, t) = super::props_component::pin_of_pad(&st.part_feed.pad_pins, &number);
            (n.to_string(), t.to_string())
        };
        read_row(ui, "Pin Name", &pin_name);
        read_row(ui, "Pin Type", &pin_type);
        let rows = props_classes::rows(pcb, ClassOf::Pad(fi, &number));
        props_classes::show_form(ui, &rows);
    }

    if section_mem(ui, "Pad › Pad Stack", "Pad Stack") {
        thumbnail(ui, &pad, copper);
        read_row(ui, "Shape", shape_name(pad.shape));
        read_row(
            ui,
            "Size",
            &format!(
                "{} x {}",
                crate::units::len_label(pad.size[0].mm() as f64, mm),
                crate::units::len_label(pad.size[1].mm() as f64, mm)
            ),
        );
        read_row(ui, "Corner Radius", &crate::units::len_label(pad.corner_radius.mm() as f64, mm));
        read_row(
            ui,
            "Hole",
            &if pad.hole.mm() > 0.0 {
                crate::units::len_label(pad.hole.mm() as f64, mm)
            } else {
                "None".into()
            },
        );
        read_row(ui, "Slot", &crate::units::len_label(pad.slot.mm() as f64, mm));
        read_row(ui, "Stack", if pad.stack.is_some() { "Per layer" } else { "Simple" });
    }

    if section_mem(ui, "Pad › Mask & Paste", "Mask & Paste") {
        read_row(ui, "Mask", if pad.mask == PadMask::Tented { "Tented" } else { "Exposed" });
        read_row(ui, "Mask Expansion", &crate::units::len_label(pad.mask_expansion.mm() as f64, mm));
        read_row(ui, "Paste", if pad.paste { "Yes" } else { "No" });
        let pe = pad.paste_expansion.map_or("-".to_string(), |e| crate::units::len_label(e.mm() as f64, mm));
        read_row(ui, "Paste Expansion", &pe);
    }

    if section_mem(ui, "Pad › Connection", "Connection") {
        let cur = fp.pad_connect.iter().find(|(n, _)| *n == number).map_or(PadConnect::Rule, |(_, c)| *c);
        let mut sel = cur;
        ui_kit::prop_row(ui, "Thermal Relief", |ui| {
            crate::ui_kit::combo(ui, "pad_thermal", cur.name(), crate::ui_kit::ComboW::Medium, |ui| {
                for c in PadConnect::ALL {
                    ui.selectable_value(&mut sel, c, c.name());
                }
            });
        });
        if sel != cur {
            let list = &mut pcb.footprints[fi].pad_connect;
            list.retain(|(n, _)| *n != number);
            if !sel.is_rule() {
                list.push((number.clone(), sel));
            }
            changed = true;
        }
        // A board test point's own pad is a test point by what it is (`testpoint::marks`): shown, not changed here.
        let own = crate::board::testpoint::is_own(pcb, &des, &number);
        let marks = crate::board::testpoint::marks(pcb);
        for (label, bottom) in [("Test Point (Top)", false), ("Test Point (Bottom)", true)] {
            let on = marks.iter().any(|t| t.designator == des && t.pad == number && t.bottom == bottom);
            let mut v = on;
            ui_kit::prop_row(ui, label, |ui| {
                ui.add_enabled(!own, egui::Checkbox::without_text(&mut v))
                    .on_disabled_hover_text("A test point from the schematic: its side is the component's side");
            });
            if v != on {
                set_test_point(&mut pcb.testpoints, &des, &number, bottom, v);
                changed = true;
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_workspace;

    fn demo_board() -> Box<Pcb> {
        demo_workspace()
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find_map(|d| match &d.kind {
                DocKind::Pcb(p) if d.name == "DemoBoard.PcbDoc" => Some(p.clone()),
                _ => None,
            })
            .expect("demo workspace has DemoBoard.PcbDoc")
    }

    #[test]
    fn find_pad_resolves_designator_and_number() {
        let pcb = demo_board();
        let f = &pcb.footprints[0];
        let def = pcb.def_of(f).expect("definition");
        let num = def.pads[0].number.clone();
        assert_eq!(find_pad(&pcb, &f.designator, &num), Ok((0, 0)));
        assert!(find_pad(&pcb, "NOPE", "1").is_err());
        assert!(find_pad(&pcb, &f.designator, "no-such-pad").is_err());
    }

    #[test]
    fn selected_needs_the_pad_as_only_object() {
        let pcb = demo_board();
        let mut st = PcbState::new();
        assert_eq!(selected(&st, &pcb), None, "nothing selected yet");
        st.sel = PcbSel::Fp(0);
        assert_eq!(selected(&st, &pcb), None, "a component shows the component form");
        st.sel = PcbSel::Pad(0, 0);
        assert_eq!(selected(&st, &pcb), Some((0, 0)));
        super::super::selection::select_list(&mut st, vec![PcbSel::Pad(0, 0), PcbSel::Pad(0, 1)]);
        assert_eq!(selected(&st, &pcb), None, "several pads take the multi form");
        st.multi.clear();
        st.sel = PcbSel::Pad(0, 999);
        assert_eq!(selected(&st, &pcb), None, "pad index out of range");
    }

    #[test]
    fn set_pad_net_replaces_and_clears() {
        let mut f = Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            footprint: String::new(),
            designator: "U".into(),
            comment: String::new(),
            pos: [Nm::ZERO; 2],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
            uid: 0,
        };
        set_pad_net(&mut f, "1", NetId(4));
        set_pad_net(&mut f, "1", NetId(5));
        assert_eq!(f.pad_nets, vec![("1".to_string(), NetId(5))]);
        set_pad_net(&mut f, "1", NetId::NONE);
        assert!(f.pad_nets.is_empty());
    }

    #[test]
    fn shape_kinds_are_round_rectangle_slot_and_custom_names() {
        assert!(same_kind(PadShape::Rect, PadShape::Rect));
        assert!(!same_kind(PadShape::Round, PadShape::Slot));
        assert_eq!(shape_name(PadShape::Rect), "Rectangle");
        assert_eq!(shape_name(PadShape::Slot), "Slot");
        assert_eq!(shape_name(PadShape::Custom), "Custom");
    }
}
