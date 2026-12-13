//! The editor side of `pcb_geom/props_via.rs`: the items that draw, read the editor state or test it. The rest is re-exported.

use super::origin;
use super::props_track::{self as pt, check, find_bar, len_field, net_combo, net_options, shared, wanted, MIXED};
use crate::model::*;
pub(crate) use crate::pcb_geom::props_via::*;
use crate::ui_kit;
use crate::ui_kit::mixed::{common, xy_row, MixedCheck, MixedChoice};
use crate::ui_kit::section_mem;
use crate::units::Nm;
use eframe::egui::Ui;

/// The Properties panel for `idx` (indexes of vias, all valid). Returns true when the board changed.
pub fn form(ui: &mut Ui, pcb: &mut Pcb, idx: &[usize], mm: bool, col: &dyn Fn(Layer) -> eframe::egui::Color32) -> bool {
    if let [v] = idx {
        crate::app::similar_section::board_section(ui, pcb, None, Some(crate::model::BoardItem::Via(*v)), crate::pcb::PcbSel::Via(*v));
    }
    let q = find_bar(ui);
    let single = idx.len() == 1;
    let mut changed = false;
    let mut sets: Vec<ViaSet> = vec![];
    let mut tps: Vec<(bool, bool)> = vec![];
    let mut xy_typed: (Option<f32>, Option<f32>) = (None, None);

    ui.horizontal(|ui| {
        ui.label(ui_kit::bold_text("Via"));
        ui.with_layout(eframe::egui::Layout::right_to_left(eframe::egui::Align::Center), |ui| {
            ui.weak(format!("{} selected", idx.len()));
        });
    });
    ui.separator();

    let stack = pcb.stackup.clone();
    let cu = stack.copper_layers();
    let tpls = stack.via_template_list();
    let vias: Vec<&Via> = idx.iter().map(|&i| &pcb.vias[i]).collect();
    let opts = net_options(pcb);
    let k = shown_len(1.0, mm) as f32;

    // ---- Location
    if section_mem(ui, "Via › Location", "Location") {
        if wanted(&q, "Location") || wanted(&q, "X/Y") {
            let suffix = if mm { " mm" } else { " mil" };
            let decimals = if mm { 3 } else { 1 };
            let ux = common(vias.iter().map(|v| user_nm(pcb, v.pos).0));
            let uy = common(vias.iter().map(|v| user_nm(pcb, v.pos).1));
            let shown = |v: Option<i64>| v.map(|n| (n as f64 / 1e6 * k as f64) as f32);
            xy_typed = xy_row(ui, "via_xy", "Location", shown(ux), shown(uy), suffix, decimals);
        }
        if wanted(&q, ui_kit::LOCK_LABEL) {
            let locked = common(vias.iter().map(|v| v.locked));
            if let Some(on) = ui_kit::lock_row_mixed(ui, locked) {
                sets.push(ViaSet::Locked(on));
            }
        }
    }

    // ---- Net Information
    if section_mem(ui, "Via › Net Information", "Net Information") {
        if wanted(&q, "Net") {
            let net_now = common(vias.iter().map(|v| v.net));
            ui_kit::prop_row(ui, "Net", |ui| {
                if let Some(net) = net_combo(ui, "via_net", net_now, &opts) {
                    sets.push(ViaSet::Net(net));
                }
            });
        }
        if wanted(&q, "Classes") {
            let rows: Vec<Vec<crate::pcb::props_classes::ClassRow>> = (0..idx.len())
                .map(|n| crate::pcb::props_classes::rows(pcb, crate::pcb::props_classes::ClassOf::Via(idx[n])))
                .collect();
            if rows.windows(2).all(|w| w[0] == w[1]) {
                crate::pcb::props_classes::show(ui, &rows[0]);
            } else {
                ui_kit::prop_row(ui, "Classes", |ui| ui.weak(MIXED));
            }
        }
        if wanted(&q, "Propagation Delay") {
            let delays: Vec<Option<f64>> = vias.iter().map(|v| barrel_delay_ps(pcb, v)).collect();
            let text = match common(delays.iter().map(|d| d.map(|x| (x * 100.0).round() as i64))) {
                Some(Some(c)) => format!("{:.2} ps", c as f64 / 100.0),
                Some(None) => "-".to_string(),
                None => MIXED.to_string(),
            };
            ui_kit::prop_row(ui, "Propagation Delay", |ui| {
                ui.label(text)
                    .on_hover_text("The barrel's length through the stack times the delay per mm of the net's routed copper (see Net Information of a track).");
            });
        }
    }

    // ---- Definition
    if section_mem(ui, "Via › Definition", "Definition") {
        let spans: Vec<(Layer, Layer)> = vias.iter().map(|v| span_of(v, &cu)).collect();
        let span_now = common(spans.iter().copied());
        let type_now = common(vias.iter().map(|v| via_type(&stack, v)));
        if wanted(&q, "Via Type") {
            let mut types = types_in(&stack);
            if let Some(t) = type_now {
                if !types.contains(&t) {
                    types.push(t);
                }
            }
            let names: Vec<(ViaType, String)> = types.iter().map(|t| (*t, t.name().to_string())).collect();
            let picked_t = ui_kit::prop_row(ui, "Via Type", |ui| MixedChoice::new("via_type", type_now, &names).show(ui));
            if let Some(t) = picked_t {
                // The first drill pair of that type; the span becomes it.
                if let Some(d) = pairs_of_type(&stack, t).first() {
                    let (a, b) = canonical_span(&cu, d.from, d.to);
                    sets.push(ViaSet::Span(a, b));
                }
            }
        }
        if wanted(&q, "Span") {
            let pairs: Vec<DrillPair> = match type_now {
                Some(t) => pairs_of_type(&stack, t),
                None => stack.drill_pairs_or_default(),
            };
            let mut opts_span: Vec<((Layer, Layer), String)> = vec![];
            for d in &pairs {
                let (a, b) = canonical_span(&cu, d.from, d.to);
                if !opts_span.iter().any(|(s, _)| *s == (a, b)) {
                    opts_span.push(((a, b), span_text(a, b, d.laser)));
                }
            }
            if let Some(s) = span_now {
                if !opts_span.iter().any(|(x, _)| *x == s) {
                    opts_span.push((s, span_text(s.0, s.1, false)));
                }
            }
            let picked_s = ui_kit::prop_row(ui, "Span", |ui| MixedChoice::new("via_span", span_now, &opts_span).show(ui));
            if let Some(s) = picked_s {
                sets.push(ViaSet::Span(s.0, s.1));
            }
        }
        if wanted(&q, "Template") {
            let tpl_now = common(vias.iter().map(|v| v.template.clone()));
            let text = match &tpl_now {
                None => MIXED.to_string(),
                Some(None) => "Custom".to_string(),
                Some(Some(n)) => n.clone(),
            };
            let mut picked: Option<Option<usize>> = None;
            ui_kit::prop_row(ui, "Template", |ui| {
                ui_kit::combo(ui, "via_tpl", text, ui_kit::ComboW::Medium, |ui| {
                    for (i, t) in tpls.iter().enumerate() {
                        if ui.selectable_label(tpl_now == Some(Some(t.name.clone())), t.name.as_str()).clicked() {
                            picked = Some(Some(i));
                        }
                    }
                    if ui.selectable_label(tpl_now == Some(None), "Custom").clicked() {
                        picked = Some(None);
                    }
                });
            });
            match picked {
                Some(Some(i)) => sets.push(ViaSet::Apply(tpls[i].clone())),
                Some(None) => sets.push(ViaSet::Custom),
                None => {}
            }
        }
    }

    // ---- Via Stack
    if section_mem(ui, "Via › Via Stack", "Via Stack") {
        let geom_same = vias.windows(2).all(|w| !differs_geometry(w[0], w[1]));
        if wanted(&q, "Via Stack") {
            if geom_same {
                crate::pcb::props_via_stack::thumbnail(ui, pcb, idx[0], col);
            } else {
                ui_kit::prop_row(ui, "Via Stack", |ui| ui.weak(MIXED));
            }
        }
        let mode_now = common(vias.iter().map(|v| mode_index(&v.stack)));
        if wanted(&q, "Mode") {
            let modes: Vec<(usize, String)> = MODES.iter().map(|(k, n)| (*k, n.to_string())).collect();
            if let Some(k) = ui_kit::prop_row(ui, "Mode", |ui| MixedChoice::new("via_mode", mode_now, &modes).show(ui)) {
                sets.push(ViaSet::Mode(k));
            }
        }
        match mode_now {
            Some(1) => {
                let tmb: Vec<[Nm; 3]> = vias.iter().map(|v| tmb_of(v, &cu)).collect();
                for (i, (label, id)) in [
                    ("Top Diameter", "via_tmb_top"),
                    ("Inner Diameter", "via_tmb_mid"),
                    ("Bottom Diameter", "via_tmb_bot"),
                ]
                .into_iter()
                .enumerate()
                {
                    if wanted(&q, label) {
                        ui_kit::prop_row(ui, label, |ui| {
                            if let Some(d) = len_field(ui, id, common(tmb.iter().map(|t| t[i])), mm, true, ui.available_width()) {
                                sets.push(ViaSet::Tmb(i, d));
                            }
                        });
                    }
                }
            }
            Some(2) => {
                if wanted(&q, "Diameter") {
                    crate::pcb::props_via_stack::full_stack_table(ui, pcb, idx, mm, &mut sets);
                }
            }
            _ => {
                if wanted(&q, "Diameter") {
                    let dia_now = common(vias.iter().map(|v| v.dia));
                    ui_kit::prop_row(ui, "Diameter", |ui| {
                        if let Some(d) = len_field(ui, "via_dia", dia_now, mm, true, ui.available_width()) {
                            sets.push(ViaSet::Dia(d));
                        }
                    });
                }
            }
        }
        if wanted(&q, "Hole Size") {
            let hole_now = common(vias.iter().map(|v| v.hole));
            ui_kit::prop_row(ui, "Hole Size", |ui| {
                if let Some(h) = len_field(ui, "via_hole", hole_now, mm, true, ui.available_width()) {
                    sets.push(ViaSet::Hole(h));
                }
            });
        }
        if wanted(&q, "Tolerance") {
            ui_kit::prop_row(ui, "Tolerance", |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label("+");
                let p = common(vias.iter().map(|v| v.hole_tol[0]));
                if let Some(d) = len_field(ui, "via_tol_p", p, mm, true, 70.0) {
                    sets.push(ViaSet::HoleTol(0, d));
                }
                ui.label("\u{2212}");
                let m = common(vias.iter().map(|v| v.hole_tol[1]));
                if let Some(d) = len_field(ui, "via_tol_m", m, mm, true, 70.0) {
                    sets.push(ViaSet::HoleTol(1, d));
                }
            });
        }
        if wanted(&q, "Remove Unused Pads") {
            let rm = common(vias.iter().map(|v| v.remove_unused_pads));
            ui_kit::prop_row(ui, "Remove Unused Pads", |ui| {
                if let Some(on) = MixedCheck::new("via_rm_pads", rm).show(ui) {
                    sets.push(ViaSet::RemoveUnused(on));
                }
            });
        }
    }

    // ---- Connection
    if section_mem(ui, "Via › Connection", "Connection") {
        if wanted(&q, "Connect") {
            let conn_now = common(vias.iter().map(|v| v.connect));
            let opts_c: Vec<(PadConnect, String)> = PadConnect::ALL.iter().map(|p| (*p, p.name().to_string())).collect();
            ui_kit::prop_row(ui, "Connect", |ui| {
                if let Some(c) = MixedChoice::new("via_connect", conn_now, &opts_c).show(ui) {
                    sets.push(ViaSet::Connect(c));
                }
            });
        }
        if wanted(&q, "Connected Layers") {
            let layers: Vec<String> = vias
                .iter()
                .map(|v| connected_layers(pcb, v).iter().map(|l| short_layer(*l)).collect::<Vec<_>>().join(", "))
                .collect();
            let text = match common(layers.iter().cloned()) {
                Some(s) if s.is_empty() => "-".to_string(),
                Some(s) => s,
                None => MIXED.to_string(),
            };
            ui_kit::prop_row(ui, "Connected Layers", |ui| {
                ui.add(eframe::egui::Label::new(eframe::egui::RichText::new(text).color(ui_kit::pal::WEAK)));
            });
        }
    }

    // ---- Fabrication
    if section_mem(ui, "Via › Fabrication", "Fabrication") {
        if wanted(&q, "Fill") {
            let fill_now = common(vias.iter().map(|v| v.fill));
            let opts_f: Vec<(ViaFill, String)> = FILLS.iter().map(|(f, l)| (*f, l.to_string())).collect();
            ui_kit::prop_row(ui, "Fill", |ui| {
                if let Some(f) = MixedChoice::new("via_fill", fill_now, &opts_f).show(ui) {
                    sets.push(ViaSet::Fill(f));
                }
            });
        }
        if wanted(&q, "Tent Top") {
            let tent_top = common(vias.iter().map(|v| v.tented[0]));
            ui_kit::prop_row(ui, "Tent Top", |ui| {
                if let Some(on) = MixedCheck::new("via_tent_top", tent_top).show(ui) {
                    sets.push(ViaSet::Tent(0, on));
                }
            });
        }
        if wanted(&q, "Tent Bottom") {
            let tent_bot = common(vias.iter().map(|v| v.tented[1]));
            ui_kit::prop_row(ui, "Tent Bottom", |ui| {
                if let Some(on) = MixedCheck::new("via_tent_bot", tent_bot).show(ui) {
                    sets.push(ViaSet::Tent(1, on));
                }
            });
        }
        if wanted(&q, "Back-drill") {
            let bd_now = shared(vias.iter().map(|v| v.backdrill));
            ui_kit::prop_row(ui, "Back-drill", |ui| {
                let on_now = bd_now.map(|b| b.is_some());
                if let Some(on) = check(ui, "Back-drill", on_now, true) {
                    sets.push(ViaSet::BackdrillOn(on));
                }
            });
            if let Some(Some(bd)) = bd_now {
                if wanted(&q, "From") {
                    ui_kit::prop_row(ui, "From", |ui| {
                        let mut top = bd.from_top;
                        let before = top;
                        ui.radio_value(&mut top, true, "Top Layer");
                        ui.radio_value(&mut top, false, "Bottom Layer");
                        if top != before {
                            sets.push(ViaSet::BackdrillFromTop(top));
                        }
                    });
                }
                if wanted(&q, "Keep Layer") {
                    ui_kit::prop_row(ui, "Keep Layer", |ui| {
                        let keep_opts: Vec<(Layer, String)> = cu.iter().map(|l| (*l, l.name())).collect();
                        if let Some(l) = MixedChoice::new("via_bd_keep", Some(bd.keep_layer), &keep_opts).show(ui) {
                            sets.push(ViaSet::BackdrillKeep(l));
                        }
                    });
                }
                if wanted(&q, "Back-drill Diameter") {
                    ui_kit::prop_row(ui, "Back-drill Diameter", |ui| {
                        if let Some(d) = len_field(ui, "via_bd_dia", Some(bd.dia), mm, true, ui.available_width()) {
                            sets.push(ViaSet::BackdrillDia(d));
                        }
                    });
                }
            }
        }
        for (bottom, label, id) in [(false, "Test Point Top", "via_tp_top"), (true, "Test Point Bottom", "via_tp_bot")] {
            if wanted(&q, label) {
                let now = common(idx.iter().map(|&i| has_test_point(&pcb.testpoints, i, bottom)));
                ui_kit::prop_row(ui, label, |ui| {
                    if let Some(on) = MixedCheck::new(id, now).show(ui) {
                        tps.push((bottom, on));
                    }
                });
            }
        }
    }

    // Apply: the position first (absolute, one axis at a time), then the fields, then the test points.
    if xy_typed.0.is_some() || xy_typed.1.is_some() {
        for &i in idx {
            let (ux, uy) = origin::to_user(pcb, pcb.vias[i].pos);
            let nx = xy_typed.0.map_or(ux, |v| (v / k) as f64);
            let ny = xy_typed.1.map_or(uy, |v| (v / k) as f64);
            let p = origin::from_user(pcb, nx, ny);
            if pcb.vias[i].pos != p {
                pcb.vias[i].pos = p;
                changed = true;
            }
        }
    }
    changed |= set_vias_all(&mut pcb.vias, idx, &cu, &sets);
    for (bottom, on) in tps {
        for &i in idx {
            changed |= set_test_point(&mut pcb.testpoints, i, bottom, on);
        }
    }
    if single {
        let i = idx[0];
        let props = pcb.item_props(BoardItem::Via(i));
        let net = pcb.vias[i].net;
        let pair = pcb.diff_pairs.iter().any(|d| d.positive == net || d.negative == net);
        pt::rules_section(ui, "Via", pcb, &props, pair);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cu6() -> Vec<Layer> {
        vec![Layer::Top, Layer::Mid(1), Layer::Mid(2), Layer::Mid(3), Layer::Mid(4), Layer::Bottom]
    }

    fn via(from: Layer, to: Layer) -> Via {
        Via { from, to, ..Via::default() }
    }

    fn tpl(name: &str, from: Layer, to: Layer, dia: f64, hole: f64) -> ViaTemplate {
        ViaTemplate {
            name: name.into(),
            from,
            to,
            dia: Nm::from_mm(dia),
            hole: Nm::from_mm(hole),
            ..ViaTemplate::through()
        }
    }

    #[test]
    fn span_labels_use_short_layer_names() {
        assert_eq!(span_text(Layer::Top, Layer::Mid(1), false), "Top \u{2013} L2");
        assert_eq!(span_text(Layer::Top, Layer::Mid(1), true), "Top \u{2013} L2 (laser)");
        assert_eq!(span_text(Layer::Mid(2), Layer::Bottom, false), "L3 \u{2013} Bottom");
    }

    #[test]
    fn span_type_follows_outer_layers_and_laser() {
        let cu = cu6();
        assert_eq!(span_type(&cu, Layer::Top, Layer::Bottom, false), ViaType::Through);
        assert_eq!(span_type(&cu, Layer::Top, Layer::Mid(2), false), ViaType::Blind);
        assert_eq!(span_type(&cu, Layer::Mid(1), Layer::Mid(2), false), ViaType::Buried);
        assert_eq!(span_type(&cu, Layer::Top, Layer::Mid(1), true), ViaType::Microvia);
    }

    #[test]
    fn types_and_pairs_come_from_the_drill_pairs() {
        let mut s = Stackup::with_copper_layers(6);
        assert_eq!(types_in(&s), vec![ViaType::Through], "no drill pairs: the standard through via only");
        s.drill_pairs = vec![
            DrillPair {
                from: Layer::Top,
                to: Layer::Bottom,
                laser: false,
                backdrill: false,
            },
            DrillPair {
                from: Layer::Top,
                to: Layer::Mid(1),
                laser: true,
                backdrill: false,
            },
        ];
        assert_eq!(types_in(&s), vec![ViaType::Through, ViaType::Microvia]);
        assert_eq!(pairs_of_type(&s, ViaType::Microvia).len(), 1);
    }

    #[test]
    fn canonical_span_puts_the_upper_layer_first() {
        let cu = cu6();
        assert_eq!(canonical_span(&cu, Layer::Bottom, Layer::Top), (Layer::Top, Layer::Bottom));
        assert_eq!(span_of(&via(Layer::Mid(2), Layer::Top), &cu), (Layer::Top, Layer::Mid(2)));
    }

    #[test]
    fn matches_template_compares_span_sizes_stack_fill_tenting_and_unused_pads() {
        let t = tpl("Through", Layer::Top, Layer::Bottom, 0.6, 0.3);
        let v = Via {
            dia: t.dia,
            hole: t.hole,
            ..via(Layer::Bottom, Layer::Top)
        };
        assert!(matches_template(&v, &t), "span order does not matter");
        assert!(!matches_template(
            &Via {
                dia: Nm::from_mm(0.5),
                ..v.clone()
            },
            &t
        ));
        assert!(!matches_template(
            &Via {
                hole: Nm::from_mm(0.25),
                ..v.clone()
            },
            &t
        ));
        assert!(!matches_template(
            &Via {
                stack: ViaStack::Full(vec![]),
                ..v.clone()
            },
            &t
        ));
        assert!(!matches_template(
            &Via {
                fill: ViaFill::Filled,
                ..v.clone()
            },
            &t
        ));
        assert!(!matches_template(
            &Via {
                tented: [true, false],
                ..v.clone()
            },
            &t
        ));
        assert!(!matches_template(
            &Via {
                remove_unused_pads: true,
                ..v.clone()
            },
            &t
        ));
        assert!(!matches_template(&via(Layer::Top, Layer::Mid(1)), &t), "another span");
    }

    #[test]
    fn a_template_gives_its_fields_and_its_name() {
        let t = tpl("Micro", Layer::Top, Layer::Mid(1), 0.25, 0.1);
        let v = via_from_template([Nm::ZERO; 2], &t);
        assert_eq!(v.template.as_deref(), Some("Micro"));
        assert!(matches_template(&v, &t));
    }

    #[test]
    fn applying_a_template_sets_every_field_and_names_it() {
        let cu = cu6();
        let t = tpl("Micro", Layer::Top, Layer::Mid(1), 0.25, 0.1);
        let mut vias = vec![via(Layer::Top, Layer::Bottom), via(Layer::Top, Layer::Bottom)];
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::Apply(t.clone())));
        assert_eq!((vias[0].from, vias[0].to), (Layer::Top, Layer::Mid(1)));
        assert_eq!(vias[0].dia, Nm::from_mm(0.25));
        assert_eq!(vias[0].template.as_deref(), Some("Micro"));
        assert_eq!(vias[1].template, None, "unselected via unchanged");
    }

    #[test]
    fn a_hand_change_of_a_template_field_makes_the_via_custom() {
        let cu = cu6();
        let t = tpl("Through", Layer::Top, Layer::Bottom, 0.6, 0.3);
        let mut vias = vec![via_from_template([Nm::ZERO; 2], &t)];
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::Dia(Nm::from_mm(0.5))));
        assert_eq!(vias[0].template, None);
        // a hole change on a Custom via stays Custom; a net change keeps the template
        let mut named = vec![via_from_template([Nm::ZERO; 2], &t)];
        assert!(set_vias(&mut named, &[0], &cu, ViaSet::Net(NetId(3))));
        assert_eq!(named[0].template.as_deref(), Some("Through"));
        assert!(set_vias(&mut named, &[0], &cu, ViaSet::Custom));
        assert_eq!(named[0].template, None);
    }

    #[test]
    fn mode_changes_build_tmb_and_full_stacks_from_the_span() {
        let cu = cu6();
        let mut vias = vec![Via {
            dia: Nm::from_mm(0.6),
            ..via(Layer::Top, Layer::Bottom)
        }];
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::Mode(1)));
        assert_eq!(
            vias[0].stack,
            ViaStack::TopMidBottom {
                top: Nm::from_mm(0.6),
                mid: Nm::from_mm(0.6),
                bottom: Nm::from_mm(0.6)
            }
        );
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::Tmb(2, Nm::from_mm(0.8))));
        assert_eq!(tmb_of(&vias[0], &cu), [Nm::from_mm(0.6), Nm::from_mm(0.6), Nm::from_mm(0.8)]);
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::Mode(2)));
        match &vias[0].stack {
            ViaStack::Full(list) => assert_eq!(list.len(), 6, "one entry per copper layer of the span"),
            other => panic!("expected Full, got {other:?}"),
        }
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::FullDia(Layer::Mid(2), Nm::from_mm(0.3))));
        assert_eq!(pad_dia_for(&vias[0], Layer::Mid(2), &cu), Nm::from_mm(0.3));
        assert_eq!(pad_dia_for(&vias[0], Layer::Mid(1), &cu), Nm::from_mm(0.6));
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::Mode(0)));
        assert!(vias[0].stack.is_simple());
    }

    fn pad_dia_for(v: &Via, l: Layer, cu: &[Layer]) -> Nm {
        let (a, b) = span_of(v, cu);
        v.stack.dia_on(l, v.dia, a, b)
    }

    #[test]
    fn span_applies_to_every_selected_via() {
        let cu = cu6();
        let mut vias = vec![via(Layer::Top, Layer::Bottom), via(Layer::Top, Layer::Bottom), via(Layer::Top, Layer::Bottom)];
        assert!(set_vias(&mut vias, &[0, 2], &cu, ViaSet::Span(Layer::Top, Layer::Mid(1))));
        assert_eq!((vias[0].from, vias[0].to), (Layer::Top, Layer::Mid(1)));
        assert_eq!((vias[1].from, vias[1].to), (Layer::Top, Layer::Bottom), "unselected via unchanged");
        assert_eq!((vias[2].from, vias[2].to), (Layer::Top, Layer::Mid(1)));
    }

    #[test]
    fn diameter_mixed_then_shared_after_edit() {
        let cu = cu6();
        let mut vias = vec![
            Via {
                dia: Nm::from_mm(0.4),
                ..via(Layer::Top, Layer::Bottom)
            },
            Via {
                dia: Nm::from_mm(0.6),
                ..via(Layer::Top, Layer::Bottom)
            },
        ];
        assert_eq!(shared(vias.iter().map(|v| v.dia)), None);
        set_vias(&mut vias, &[0, 1], &cu, ViaSet::Dia(Nm::from_mm(0.5)));
        assert_eq!(shared(vias.iter().map(|v| v.dia)), Some(Nm::from_mm(0.5)));
    }

    #[test]
    fn tenting_fill_and_flags_apply() {
        let cu = cu6();
        let mut vias = vec![via(Layer::Top, Layer::Bottom)];
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::Tent(1, true)));
        assert_eq!(vias[0].tented, [false, true]);
        assert!(!set_vias(&mut vias, &[0], &cu, ViaSet::Tent(1, true)), "same value is no change");
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::Fill(ViaFill::Filled)));
        assert_eq!(vias[0].fill, ViaFill::Filled);
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::RemoveUnused(true)));
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::Connect(PadConnect::Direct)));
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::HoleTol(1, Nm::from_mm(0.05))));
        assert_eq!(vias[0].hole_tol, [Nm::ZERO, Nm::from_mm(0.05)]);
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::Locked(true)));
        assert!(vias[0].locked);
    }

    #[test]
    fn backdrill_on_starts_from_top_then_edits_only_when_present() {
        let cu = cu6();
        let mut vias = vec![
            Via {
                hole: Nm::from_mm(0.2),
                ..via(Layer::Top, Layer::Bottom)
            },
            via(Layer::Top, Layer::Bottom),
        ];
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::BackdrillOn(true)));
        let bd = vias[0].backdrill.expect("on");
        assert!(bd.from_top);
        assert_eq!(bd.keep_layer, Layer::Mid(4));
        assert_eq!(bd.dia, Nm::from_mm(0.2));
        assert!(vias[1].backdrill.is_none());
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::BackdrillDia(Nm::from_mm(0.3))));
        assert_eq!(vias[0].backdrill.unwrap().dia, Nm::from_mm(0.3));
        assert!(
            !set_vias(&mut vias, &[1], &cu, ViaSet::BackdrillDia(Nm::from_mm(0.3))),
            "no back-drill to change"
        );
        assert!(set_vias(&mut vias, &[0], &cu, ViaSet::BackdrillOn(false)));
        assert!(vias[0].backdrill.is_none());
    }

    #[test]
    fn test_points_are_set_and_cleared_per_side() {
        let mut tps = vec![];
        assert!(set_test_point(&mut tps, 3, true, true));
        assert!(!set_test_point(&mut tps, 3, true, true), "already there");
        assert!(has_test_point(&tps, 3, true));
        assert!(!has_test_point(&tps, 3, false));
        assert!(set_test_point(&mut tps, 3, true, false));
        assert!(tps.is_empty());
    }

    #[test]
    fn bad_indexes_are_skipped() {
        let cu = cu6();
        let mut vias = vec![via(Layer::Top, Layer::Bottom)];
        assert!(!set_vias(&mut vias, &[9], &cu, ViaSet::Net(NetId(3))));
    }
}
