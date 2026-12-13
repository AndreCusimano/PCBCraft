//! The editor side of `sheet_geom/part_text.rs`: the Properties of a Designator or Comment text. The geometry is re-exported.

#[cfg(test)]
use super::geom::{p2, rot_v, world_bbox};
use super::props_part::{read_field, rot_combo};
use super::{Sel, SheetState};
use crate::model::Sheet;
#[cfg(test)]
use crate::model::{Part, SymGraphic, TbAlign, TbVAlign, TextStyle};
pub(crate) use crate::sheet_geom::part_text::*;
use crate::ui_kit;
use crate::ui_kit::mixed::xy_row;
use eframe::egui::{self, pos2, vec2, Ui};

/// Properties of a component's Designator or Comment text, selected alone (`Sel::PartText`, spec §10): its absolute
/// location (the data stays an offset from the part, so the text follows it), its rotation, the text read only with
/// Edit in part (which selects the component), Visible (the part's own flag) and the Font block. Returns true when
/// the sheet changed.
pub fn text_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, i: usize, kind: PartTextKind, mm: bool) -> bool {
    let (um, go) = (st.unit_mm(), st.grid_origin(sheet));
    let legacy = super::text_style::legacy_align(sheet, Sel::PartText(i, kind));
    let heading = match kind {
        PartTextKind::Designator => "Designator",
        PartTextKind::Comment => "Comment",
    };
    let Some(part) = sheet.parts.get(i) else { return false };
    let (text, hidden) = match kind {
        PartTextKind::Designator => (part.designator.clone(), part.hide_designator),
        PartTextKind::Comment => (part.value.clone(), part.hide_comment),
    };
    let anchor_now = anchor(sheet, i, kind);
    let mut changed = false;
    ui.label(ui_kit::bold_text(heading));
    ui.separator();
    // The absolute location: the anchor of the text on the sheet, from the grid origin, typed as X and Y.
    let (xs, ys) = anchor_now.map_or((None, None), |p| {
        (Some(super::shown_of(p.x - go.x, mm, um)), Some(super::shown_of(p.y - go.y, mm, um)))
    });
    let (x, y) = xy_row(
        ui,
        &format!("ptext_loc{i}{}", kind == PartTextKind::Designator),
        "Location",
        xs,
        ys,
        super::shown_suffix(mm),
        2,
    );
    if x.is_some() || y.is_some() {
        if let Some(now) = anchor_now {
            let target = pos2(
                x.map_or(now.x, |v| super::sub_of_shown(v, mm, um) + go.x),
                y.map_or(now.y, |v| super::sub_of_shown(v, mm, um) + go.y),
            );
            move_anchor_to(sheet, i, kind, target);
            changed = true;
        }
    }
    let Some(part) = sheet.parts.get_mut(i) else { return changed };
    let rot = match kind {
        PartTextKind::Designator => &mut part.designator_rot,
        PartTextKind::Comment => &mut part.comment_rot,
    };
    ui_kit::prop_row(ui, "Rotation", |ui| changed |= rot_combo(ui, "ptext_rot", rot));
    ui_kit::prop_row(ui, "Text", |ui| {
        let shown = if hidden { "hidden" } else { text.as_str() };
        let w = ui.available_width();
        read_field(ui, shown, w);
    });
    ui_kit::prop_row(ui, "", |ui| {
        if ui
            .add(egui::Button::new("Edit in part").min_size(vec2(96.0, 20.0)))
            .on_hover_text("Select the component to change this text")
            .clicked()
        {
            st.sel = Sel::Part(i);
            st.multi.clear();
        }
    });
    let Some(part) = sheet.parts.get_mut(i) else { return changed };
    let mut visible = !hidden;
    ui_kit::prop_row(ui, "Visible", |ui| {
        if ui.checkbox(&mut visible, "").changed() {
            match kind {
                PartTextKind::Designator => part.hide_designator = !visible,
                PartTextKind::Comment => part.hide_comment = !visible,
            }
            changed = true;
        }
    });
    let own = match kind {
        PartTextKind::Designator => &mut part.designator_style,
        PartTextKind::Comment => &mut part.comment_style,
    };
    ui.add_space(4.0);
    ui_kit::sub_title(ui, "Font");
    changed |= crate::canvas::text_style_ui::TextEditor::new(
        ("sch_part_text", i, kind == PartTextKind::Designator),
        own,
        legacy,
        crate::canvas::text_style_ui::HeightUnit::Sheet,
    )
    .height(crate::canvas::text_style_ui::HeightSrc::Style(8.0))
    .show(ui);
    changed
}

#[cfg(test)]
mod upright_tests {
    use super::*;
    use crate::model::{builtin_symbol, TextAlign};

    /// The centre of the box of a text anchored at `pos` by `anchor` and turned `rot`, estimated as the sheet does.
    fn box_centre(pos: [f32; 2], shown: &str, size: f32, anchor: (TbAlign, TbVAlign), rot: u8) -> [f32; 2] {
        let st = TextStyle {
            align: anchor.0,
            valign: anchor.1,
            ..TextStyle::default()
        };
        let c = super::super::text_style::sheet_corners(pos2(pos[0], pos[1]), shown, size, &st, rot);
        [(c[0].x + c[2].x) / 2.0, (c[0].y + c[2].y) / 2.0]
    }

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
    }

    #[test]
    fn the_fixed_point_is_the_centre_of_the_box_for_every_anchor_and_turn() {
        let anchors = [TbAlign::Left, TbAlign::Center, TbAlign::Right];
        let valigns = [TbVAlign::Top, TbVAlign::Middle, TbVAlign::Bottom];
        for h in anchors {
            for v in valigns {
                for rot in 0..4u8 {
                    let st = TextStyle {
                        align: h,
                        valign: v,
                        ..TextStyle::default()
                    };
                    let got = upright_point([3.0, -7.0], "I", 8.0, TextAlign::LeftCenter, Some(&st), rot);
                    assert!(close(got, box_centre([3.0, -7.0], "I", 8.0, (h, v), rot)), "{h:?} {v:?} rot {rot}: {got:?}");
                }
            }
        }
        // A centred text: its point itself (no estimate is involved).
        let centred = TextStyle {
            align: TbAlign::Center,
            valign: TbVAlign::Middle,
            ..TextStyle::default()
        };
        assert_eq!(
            upright_point([0.0, -11.25], "i", 8.0, TextAlign::CenterCenter, Some(&centred), 0),
            [0.0, -11.25]
        );
        // No style: the legacy alignment is the anchor (left middle: the centre is half the width to the right).
        let w = super::super::text_style::text_size("AB", 8.0).x;
        assert!(close(upright_point([0.0, 0.0], "AB", 8.0, TextAlign::LeftCenter, None, 0), [w / 2.0, 0.0]));
    }

    /// The information symbol of the request: an "i" in a circle whose centre is 11.25 above the origin, anchored at its
    /// bottom centre 7 above (the user's drawing). Kept upright, its fixed point stays the circle's centre (within the
    /// text's own half height) for every turn and mirror, where the plain anchor leaves the circle.
    #[test]
    fn an_upright_text_stays_on_its_turned_point_for_every_turn_and_mirror() {
        let circle = [0.0_f32, -11.25];
        let bottom = TextStyle {
            align: TbAlign::Center,
            valign: TbVAlign::Bottom,
            ..TextStyle::default()
        };
        let local = upright_point([0.0, -7.0], "i", 8.0, TextAlign::CenterBottom, Some(&bottom), 0);
        assert!((local[1] - circle[1]).abs() < 1.0, "the box centre is about the circle's centre: {local:?}");
        let pos = [100.0, 200.0];
        for rot in 0..4u8 {
            for flip in [[1.0, 1.0], [-1.0, 1.0], [1.0, -1.0], [-1.0, -1.0]] {
                let at = upright_on_sheet(local, pos, rot, flip);
                // The symbol's shapes take the same transform: the circle's centre goes where the text's point goes.
                let c = p2(pos) + rot_v(vec2(circle[0] * flip[0], circle[1] * flip[1]), rot);
                assert!(
                    (at[0] - c.x).abs() < 1.0 && (at[1] - c.y).abs() < 1.0,
                    "rot {rot} flip {flip:?}: {at:?} vs {c:?}"
                );
                let want = p2(pos) + rot_v(vec2(local[0] * flip[0], local[1] * flip[1]), rot);
                assert!(close(at, [want.x, want.y]));
            }
            // Drawn the old way (anchored at its bottom centre, upright), a turned symbol's "i" leaves its circle: its
            // box hangs above the turned anchor, so its centre is the text's half height above that point.
            if rot % 2 == 1 {
                let anchor = p2(pos) + rot_v(vec2(0.0, -7.0), rot);
                let old_centre = box_centre([anchor.x, anchor.y], "i", 8.0, (TbAlign::Center, TbVAlign::Bottom), 0);
                let c = p2(pos) + rot_v(vec2(circle[0], circle[1]), rot);
                assert!(
                    pos2(old_centre[0], old_centre[1]).distance(c) > 4.0,
                    "rot {rot}: the plain anchor leaves the circle"
                );
            }
        }
    }

    #[test]
    fn an_upright_power_name_turns_with_the_port_and_stays_centred_and_level() {
        let mut d = builtin_symbol("Power Port").unwrap();
        for g in d.graphics.iter_mut() {
            if let SymGraphic::Text { text, upright, .. } = g {
                if text.contains("{value}") {
                    *upright = true;
                }
            }
        }
        let local = d.graphics.iter().find_map(|g| match g {
            SymGraphic::Text {
                pos,
                text,
                size,
                align,
                style,
                rot,
                ..
            } if text.contains("{value}") => Some(upright_point(
                *pos,
                &text.replace("{value}", &d.default_value),
                *size,
                *align,
                style.as_ref(),
                *rot,
            )),
            _ => None,
        });
        let local = local.unwrap();
        for rot in 0..4u8 {
            let spots = power_name_spots(&d, [50.0, 50.0], rot);
            assert_eq!(spots.len(), 1);
            let s = spots[0];
            assert!(close(s.at, upright_on_sheet(local, [50.0, 50.0], rot, [1.0, 1.0])), "rot {rot}: {:?}", s.at);
            assert_eq!((s.legacy, s.rot, s.upright), (UPRIGHT_ANCHOR, 0, true), "rot {rot}");
        }
        // A part's own look cannot move it off its point: the drawn name stays centred and level.
        let look = TextStyle {
            align: TbAlign::Left,
            valign: TbVAlign::Top,
            ..TextStyle::default()
        };
        for t in super::super::draw::power_port_texts(&d, pos2(50.0, 50.0), 1, Some(&look)) {
            assert_eq!(((t.style.align, t.style.valign), t.rot), (UPRIGHT_ANCHOR, 0));
        }
    }

    #[test]
    fn a_plain_text_keeps_the_old_place() {
        // Default off: the spots of the built-ins are the ones they always had.
        let d = builtin_symbol("Ground Port").unwrap();
        let s = power_name_spots(&d, [100.0, 100.0], 1);
        assert!(s.iter().all(|s| !s.upright));
        assert_eq!(s[0].legacy, (TbAlign::Right, TbVAlign::Middle), "a turned ground name still faces its port");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r1() -> Part {
        Part {
            designator: "R1".into(),
            value: "10k".into(),
            params: vec![("Tolerance".into(), "1%".into()), ("Power".into(), "0.1W".into())],
            ..Default::default()
        }
    }

    #[test]
    fn defaults_show_designator_and_comment_only() {
        let p = r1();
        assert_eq!(designator_text(&p).as_deref(), Some("R1"));
        assert_eq!(comment_lines(&p), vec!["10k"]);
    }

    #[test]
    fn a_shown_parameter_is_drawn_under_the_comment() {
        let mut p = r1();
        set_param_shown(&mut p, "power", true);
        assert_eq!(comment_lines(&p), vec!["10k", "0.1W"]);
        assert!(param_shown(&p, "Power"));
        set_param_shown(&mut p, "Power", false);
        assert_eq!(comment_lines(&p), vec!["10k"]);
        p.hide_designator = true;
        p.hide_comment = true;
        set_param_shown(&mut p, "Tolerance", true);
        assert_eq!(designator_text(&p), None);
        assert_eq!(comment_lines(&p), vec!["1%"]);
    }

    #[test]
    fn the_cross_is_drawn_for_dnp_and_not_in_bom_only() {
        let mut p = r1();
        use crate::model::PartType;
        assert!(cross_segments(p.bom_type, [0.0, 0.0], [10.0, 20.0]).is_empty());
        p.bom_type = PartType::DoNotPlace;
        assert_eq!(
            cross_segments(p.bom_type, [0.0, 0.0], [10.0, 20.0]),
            vec![([0.0, 0.0], [10.0, 20.0]), ([0.0, 20.0], [10.0, 0.0])]
        );
        assert_eq!(cross_segments(PartType::NotInBom, [0.0, 0.0], [10.0, 20.0]).len(), 2);
    }

    #[test]
    fn the_selection_corners_of_a_part_text_bound_its_box() {
        let mut sheet = Sheet::default();
        sheet.symbols.insert(
            "R".into(),
            crate::model::builtin_symbols().into_iter().find(|d| d.power.is_none()).expect("a plain symbol"),
        );
        sheet.parts.push(Part {
            symbol: "R".into(),
            pos: [100.0, 100.0],
            designator: "R1".into(),
            ..r1()
        });
        for turns in 0..4 {
            sheet.parts[0].designator_rot = turns;
            let (corners, at) = outline(&sheet, 0, PartTextKind::Designator).expect("drawn");
            assert_eq!(at, anchor(&sheet, 0, PartTextKind::Designator).expect("drawn"));
            let bb = eframe::egui::Rect::from_points(&corners);
            assert_eq!(bb, text_rect(&sheet, 0, PartTextKind::Designator).expect("drawn"), "turn {turns}");
        }
    }

    #[test]
    fn space_turns_a_lone_part_text_about_its_anchor_and_undoes() {
        use crate::sheet::{obj_ops, Sel, SheetState};
        let mut sheet = Sheet::default();
        sheet.symbols.insert(
            "R".into(),
            crate::model::builtin_symbols().into_iter().find(|d| d.power.is_none()).expect("a plain symbol"),
        );
        sheet.parts.push(Part {
            symbol: "R".into(),
            pos: [100.0, 100.0],
            designator: "R1".into(),
            ..r1()
        });
        let mut st = SheetState::new();
        st.sel = Sel::PartText(0, PartTextKind::Designator);
        let anchor_before = anchor(&sheet, 0, PartTextKind::Designator).expect("drawn");
        let upright = text_rect(&sheet, 0, PartTextKind::Designator).expect("drawn");
        assert!(obj_ops::rotate(&mut sheet, &mut st));
        assert_eq!(sheet.parts[0].designator_rot, 3, "counter-clockwise");
        assert_eq!(sheet.parts[0].comment_rot, 0, "the comment keeps its turn");
        assert_eq!(sheet.parts[0].pos, [100.0, 100.0], "the part does not move");
        assert_eq!(
            anchor(&sheet, 0, PartTextKind::Designator),
            Some(anchor_before),
            "the text turns about its anchor"
        );
        assert_eq!(st.undo.len(), 1, "one undo step");
        // The box of the text is turned with it: its width and height swap.
        let turned = text_rect(&sheet, 0, PartTextKind::Designator).expect("drawn");
        assert!(
            (turned.width() - upright.height()).abs() < 1e-3 && (turned.height() - upright.width()).abs() < 1e-3,
            "{upright:?} {turned:?}"
        );
        // A turn is written only when set (an upright text reads as before), and a turned one reads back.
        assert!(!serde_json::to_string(&r1()).expect("json").contains("designator_rot"));
        let back: Part = serde_json::from_str(&serde_json::to_string(&sheet.parts[0]).expect("json")).expect("reads");
        assert_eq!(back.designator_rot, 3);
    }

    #[test]
    fn part_type_is_written_only_when_not_standard_and_old_files_read_standard() {
        use crate::model::PartType;
        let mut p = r1();
        assert!(!serde_json::to_string(&p).expect("json").contains("bom_type"));
        p.bom_type = PartType::DoNotPlace;
        let json = serde_json::to_string(&p).expect("json");
        assert!(json.contains("\"bom_type\":\"do_not_place\""), "{json}");
        let back: Part = serde_json::from_str(&json).expect("back");
        assert_eq!(back.bom_type, PartType::DoNotPlace);
        let old: Part = serde_json::from_str(r#"{"symbol":"Resistor","pos":[0,0],"rot":0,"designator":"R1","value":"1k"}"#).expect("old");
        assert_eq!(old.bom_type, PartType::Standard);
        assert_eq!(PartType::parse("Do Not Place"), Some(PartType::DoNotPlace));
        assert_eq!(PartType::parse("not_in_bom"), Some(PartType::NotInBom));
        assert_eq!(PartType::parse("x"), None);
    }

    #[test]
    fn format_7_files_open_with_the_defaults() {
        let json = r#"{"symbol":"Resistor","pos":[0,0],"rot":0,"designator":"R1","value":"1k"}"#;
        let p: Part = serde_json::from_str(json).expect("old part");
        assert!(!p.hide_designator && !p.hide_comment && p.shown_params.is_empty());
        let out = serde_json::to_string(&p).expect("json");
        assert!(!out.contains("hide_") && !out.contains("shown_params"), "defaults are not written");
        let mut q = r1();
        q.hide_comment = true;
        set_param_shown(&mut q, "Power", true);
        let back: Part = serde_json::from_str(&serde_json::to_string(&q).expect("json")).expect("back");
        assert!(back.hide_comment && back.shown_params == vec!["Power".to_string()]);
    }

    fn resistor_sheet() -> Sheet {
        let part = Part {
            symbol: "Resistor".into(),
            pos: [100.0, 100.0],
            designator: "R1".into(),
            value: "10k".into(),
            ..Default::default()
        };
        let mut s = Sheet {
            parts: vec![part],
            ..Sheet::default()
        };
        s.ensure_defs();
        s
    }

    #[test]
    fn a_click_on_the_designator_selects_the_text_and_not_the_part() {
        use crate::sheet::Sel;
        let s = resistor_sheet();
        let r = text_rect(&s, 0, PartTextKind::Designator).expect("drawn");
        let on_text = crate::sheet::geom_hit::hit(&s, r.center(), 1.0, &[true; 12]);
        assert_eq!(on_text, Sel::PartText(0, PartTextKind::Designator));
        let body = world_bbox(&s, &s.parts[0]).center();
        assert_eq!(crate::sheet::geom_hit::hit(&s, body, 1.0, &[true; 12]), Sel::Part(0));
        // A hidden designator is not there to click.
        let mut hidden = resistor_sheet();
        hidden.parts[0].hide_designator = true;
        assert!(text_rect(&hidden, 0, PartTextKind::Designator).is_none());
    }

    #[test]
    fn the_designator_follows_its_part_and_keeps_its_offset() {
        let mut s = resistor_sheet();
        s.parts[0].designator_offset = Some([10.0, -5.0]);
        let before = anchor(&s, 0, PartTextKind::Designator).expect("anchor");
        s.parts[0].pos = [150.0, 100.0];
        let after = anchor(&s, 0, PartTextKind::Designator).expect("anchor");
        assert_eq!(after - before, eframe::egui::vec2(50.0, 0.0));
        assert_eq!(s.parts[0].designator_offset, Some([10.0, -5.0]), "the part's move does not touch the offset");
    }

    #[test]
    fn dragging_the_designator_moves_only_its_offset() {
        use crate::sheet::Sel;
        let s = resistor_sheet();
        let moved = crate::sheet::wire_edit::drag_result(&s, &[Sel::PartText(0, PartTextKind::Designator)], eframe::egui::vec2(20.0, 8.0), false);
        assert_eq!(moved.parts[0].pos, s.parts[0].pos, "the part stays");
        assert_eq!(moved.parts[0].designator_offset, Some([20.0, 8.0]));
        assert_eq!(moved.parts[0].comment_offset, None, "the comment stays");
    }

    #[test]
    fn a_group_move_puts_the_designator_where_it_was_relative_to_the_part() {
        use crate::sheet::Sel;
        let mut s = resistor_sheet();
        s.parts[0].designator_offset = Some([4.0, 4.0]);
        let before = anchor(&s, 0, PartTextKind::Designator).expect("anchor");
        let moved = crate::sheet::wire_edit::drag_result(
            &s,
            &[Sel::Part(0), Sel::PartText(0, PartTextKind::Designator)],
            eframe::egui::vec2(30.0, 10.0),
            false,
        );
        let after = anchor(&moved, 0, PartTextKind::Designator).expect("anchor");
        assert_eq!(after - before, eframe::egui::vec2(30.0, 10.0), "the text goes with the part, once");
    }

    #[test]
    fn deleting_a_designator_hides_it_and_keeps_the_part() {
        use crate::sheet::Sel;
        let mut s = resistor_sheet();
        assert!(crate::sheet::obj_ops::remove(&mut s, Sel::PartText(0, PartTextKind::Designator)));
        assert!(s.parts[0].hide_designator && s.parts.len() == 1);
    }

    #[test]
    fn default_spots_are_the_places_the_sheet_always_used() {
        // A two-pin part at the origin, body 0..20 x -10..10 (unrotated): designator above, comment below.
        let (d, c) = default_spots(2, [10.0, 0.0], 0, [0.0, -10.0], [20.0, 10.0]);
        assert_eq!(d.at, [10.0, -11.0]);
        assert_eq!(d.align, (TbAlign::Center, TbVAlign::Bottom));
        assert_eq!(c.at, [10.0, 11.0]);
        // Turned a quarter: beside the body.
        let (d, _) = default_spots(2, [10.0, 0.0], 1, [0.0, -10.0], [20.0, 10.0]);
        assert_eq!(d.at, [22.0, -1.0]);
        // An IC: left of the body, above it.
        let (d, c) = default_spots(8, [10.0, 0.0], 0, [0.0, -10.0], [20.0, 10.0]);
        assert_eq!((d.at, c.at), ([10.0, -11.0], [10.0, 11.0]));
        assert_eq!(d.align, (TbAlign::Left, TbVAlign::Bottom));
    }

    #[test]
    fn parts_written_before_the_styles_read_as_before_and_write_no_new_fields() {
        let old: Part = serde_json::from_str(r#"{"symbol":"Resistor","pos":[0,0],"rot":0,"designator":"R1","value":"1k"}"#).expect("old");
        assert!(old.designator_style.is_none() && old.designator_offset.is_none() && old.comment_style.is_none() && old.comment_offset.is_none());
        let json = serde_json::to_string(&old).expect("json");
        assert!(
            !["designator_style", "designator_offset", "comment_style", "comment_offset"]
                .iter()
                .any(|k| json.contains(k)),
            "{json}"
        );
    }
}

#[cfg(test)]
mod absolute_location_tests {
    use super::*;

    #[test]
    fn the_absolute_location_is_the_anchor_and_moving_it_keeps_the_part_still() {
        let mut s = Sheet::default();
        s.use_symbol("Resistor");
        s.parts.push(Part {
            symbol: "Resistor".into(),
            pos: [40.0, 20.0],
            designator: "R1".into(),
            value: "1k".into(),
            ..Default::default()
        });
        let part_before = s.parts[0].pos;
        let before = anchor(&s, 0, PartTextKind::Designator).expect("drawn");
        let target = pos2(before.x + 30.0, before.y - 12.0);
        move_anchor_to(&mut s, 0, PartTextKind::Designator, target);
        assert_eq!(anchor(&s, 0, PartTextKind::Designator), Some(target));
        assert_eq!(s.parts[0].pos, part_before, "only the text's offset moved");
        assert!(s.parts[0].designator_offset.is_some());
    }
}
