//! The editor side of `sheet_geom/obj_directive.rs`: the items that draw or read the editor state. The rest is re-exported.

use super::draw::{draw_symbol_pass, on_screen, Ink, Pass, SchColors};
use super::geom::p2;
#[cfg(test)]
use super::sym_icon::icon_bounds;
#[cfg(test)]
use super::Sel;
use super::View;
use crate::model::*;
#[cfg(test)]
use crate::power_ports::{DIFF_PAIR, NO_ERC, PARAM_SET};
pub(crate) use crate::sheet_geom::obj_directive::*;
#[cfg(test)]
use eframe::egui::{vec2, Pos2};
use eframe::egui::{Color32, Painter};

/// One pass of a directive's definition at `pos` turned by `rot`, in `color` (the definition's own colours win where it
/// sets them). The fill is the directive tint; the definition's texts are drawn in the Text pass, `value` in place of
/// `{value}` (a Parameter Set's class name).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_def(pt: &Painter, v: &View, def: &SymbolDef, pos: [f32; 2], rot: u8, color: Color32, value: &str, pass: Pass) {
    let ink = Ink {
        line: color,
        fill: color.gamma_multiply(0.22),
        pin: color,
        text: color,
    };
    draw_symbol_pass(pt, v, def, p2(pos), rot, [1.0, 1.0], &ink, value, pass);
}

/// The attachment dot of a directive on its wire.
fn stem_dot(pt: &Painter, v: &View, pos: [f32; 2], c: &SchColors) {
    pt.circle_filled(v.to_screen(p2(pos)), (0.9 * v.zoom).max(1.5), c.no_erc);
}

/// One pass of a Parameter Set drawn with its definition `def`: the drawing (Fill and Line, with the attachment dot in
/// Line). No class name is drawn: `{value}` in a user text stays empty.
pub fn draw_param_set(pt: &Painter, v: &View, p: &ParamSet, def: &SymbolDef, c: &SchColors, pass: Pass) {
    if !on_screen(pt, v, param_set_bounds(p, def)) {
        return;
    }
    draw_def(pt, v, def, p.pos, p.rot, c.no_erc, "", pass);
    if pass == Pass::Line {
        stem_dot(pt, v, p.pos, c);
    }
}

/// One pass of a Differential Pair mark drawn with its definition `def`: the drawing (Fill and Line, with the
/// attachment dot in Line). No tag is drawn.
pub fn draw_diff_mark(pt: &Painter, v: &View, m: &DiffPairMark, def: &SymbolDef, c: &SchColors, pass: Pass) {
    if !on_screen(pt, v, diff_mark_bounds(m, def)) {
        return;
    }
    draw_def(pt, v, def, m.pos, m.rot, c.no_erc, "", pass);
    if pass == Pass::Line {
        stem_dot(pt, v, m.pos, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    fn wire(points: &[[f32; 2]]) -> Wire {
        Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: points.to_vec(),
        }
    }

    /// The segments of a definition's lines, turned by `rot` and moved to `pos` (what the sheet draws).
    fn segments(def: &SymbolDef, pos: [f32; 2], rot: u8) -> Vec<(Pos2, Pos2)> {
        def.graphics
            .iter()
            .filter_map(|g| match g {
                SymGraphic::Line { a, b, .. } => Some((at(pos, rot, vec2(a[0], a[1])), at(pos, rot, vec2(b[0], b[1])))),
                _ => None,
            })
            .collect()
    }

    fn assert_segments(got: &[(Pos2, Pos2)], want: &[(Pos2, Pos2)]) {
        assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
        for (g, w) in got.iter().zip(want) {
            assert!(g.0.distance(w.0) < 1e-3 && g.1.distance(w.1) < 1e-3, "{g:?} vs {w:?}");
        }
    }

    #[test]
    fn the_no_erc_cross_draws_the_segments_it_always_did() {
        let def = builtin_def(NO_ERC).unwrap();
        // The cross is not turned (a No ERC marker has no rotation).
        let want = [
            (pos2(10.0 - 3.0, 20.0 - 3.0), pos2(10.0 + 3.0, 20.0 + 3.0)),
            (pos2(10.0 - 3.0, 20.0 + 3.0), pos2(10.0 + 3.0, 20.0 - 3.0)),
        ];
        assert_segments(&segments(&def, [10.0, 20.0], 0), &want);
    }

    #[test]
    fn the_differential_pair_mark_draws_its_stem_and_two_lines_turned_with_the_mark() {
        let def = builtin_def(DIFF_PAIR).unwrap();
        for rot in 0..4u8 {
            let pos = [50.0, 60.0];
            let want = [
                (at(pos, rot, vec2(4.0, -3.0)), at(pos, rot, vec2(11.0, -3.0))),
                (at(pos, rot, vec2(4.0, -5.0)), at(pos, rot, vec2(11.0, -5.0))),
                (at(pos, rot, vec2(0.0, 0.0)), at(pos, rot, vec2(4.0, -4.0))),
            ];
            assert_segments(&segments(&def, pos, rot), &want);
        }
        // The two pair lines are thin (0.1 U), the stem has the default width.
        let widths: Vec<Option<f32>> = def.graphics.iter().map(|g| g.style().and_then(|s| s.width)).collect();
        assert_eq!(widths, vec![Some(0.1), Some(0.1), None]);
    }

    #[test]
    fn the_parameter_set_is_a_ring_on_a_stem_with_an_upright_i() {
        let def = builtin_def(PARAM_SET).unwrap();
        let Some(SymGraphic::Circle { c, r, filled: false, style }) = def.graphics.first() else {
            panic!("the ring")
        };
        assert_eq!((*c, *r), ([0.0, -11.25], 4.007805));
        assert_eq!((style.width, style.fill, style.fill_color), (Some(0.1), Some(FillMode::None), Some(RED)));
        assert!(
            matches!(
                def.graphics[1],
                SymGraphic::Line {
                    a: [0.0, 0.0],
                    b: [0.0, -7.0],
                    ..
                }
            ),
            "the stem from the wire"
        );
        let SymGraphic::Text {
            text,
            pos,
            upright,
            style: Some(st),
            ..
        } = &def.graphics[2]
        else {
            panic!("the i")
        };
        assert_eq!((text.as_str(), *pos, *upright, st.color), ("i", [0.0, -11.5], true, Some(INFO_TEXT)));
        assert!(def.icon.texts, "the icon shows the i");
        // The pin draws no line of its own: its length is 0 (the stem is drawn).
        assert_eq!(def.pins.len(), 1);
        assert_eq!(def.pins[0].pos, [0.0, 0.0]);
        assert_eq!(def.pins[0].len, 0.0);
    }

    #[test]
    fn every_builtin_directive_has_one_pin_at_the_origin_and_no_power_style() {
        for name in [PARAM_SET, NO_ERC, DIFF_PAIR] {
            let d = builtin_def(name).unwrap();
            assert_eq!(d.name, name);
            assert_eq!(d.pins.len(), 1, "{name}");
            assert_eq!(d.pins[0].pos, [0.0, 0.0], "{name}");
            assert!(d.power.is_none(), "{name}");
        }
        assert!(builtin_def("Resistor").is_none());
    }

    #[test]
    fn an_edited_definition_moves_the_bounds_of_the_directive() {
        let p = ParamSet {
            locked: false,
            pos: [100.0, 100.0],
            rot: 0,
            class: "P".into(),
        };
        let before = param_set_bounds(&p, &builtin_def(PARAM_SET).unwrap());
        let mut edited = builtin_def(PARAM_SET).unwrap();
        edited.graphics.push(SymGraphic::Line {
            a: [-40.0, -40.0],
            b: [-30.0, -40.0],
            stroke: SymStroke::Line,
            style: SymStyle::default(),
        });
        let after = param_set_bounds(&p, &edited);
        assert!(
            after.left() < before.left() && after.left() < 61.0,
            "the edited drawing's extent counts: {after:?}"
        );
    }

    /// The selection box hugs the drawing: one point of room around the drawn shapes, for every turn, and nothing of
    /// the old name frame (a Parameter Set with a long class name is no wider).
    #[test]
    fn the_bounds_hug_the_drawing_for_every_turn() {
        for name in [PARAM_SET, DIFF_PAIR] {
            let def = builtin_def(name).unwrap();
            let (mn, mx) = icon_bounds(&def).unwrap();
            let w = mx[0].max(0.0) - mn[0].min(0.0) + 2.0;
            let h = mx[1].max(0.0) - mn[1].min(0.0) + 2.0;
            for rot in 0..4u8 {
                let pos = [40.0, 70.0];
                let b = if name == PARAM_SET {
                    param_set_bounds(
                        &ParamSet {
                            locked: false,
                            pos,
                            rot,
                            class: "AVeryLongClassName".into(),
                        },
                        &def,
                    )
                } else {
                    diff_mark_bounds(&DiffPairMark { locked: false, pos, rot }, &def)
                };
                let (bw, bh) = if rot % 2 == 0 { (w, h) } else { (h, w) };
                assert!((b.width() - bw).abs() < 1e-3 && (b.height() - bh).abs() < 1e-3, "{name} rot {rot}: {b:?}");
                assert!(b.contains(pos2(pos[0], pos[1])), "the stem point is inside");
            }
        }
    }

    #[test]
    fn the_flag_stands_above_the_stem_point_and_turns_with_rot() {
        let p = ParamSet {
            locked: false,
            pos: [100.0, 100.0],
            rot: 0,
            class: "Power".into(),
        };
        let b = param_set_bbox(&p);
        assert!(b.contains(pos2(100.0, 100.0 - STEM)), "the stem is inside the bounds");
        assert!(b.contains(pos2(105.0, 100.0 - STEM - 2.0)), "the flag is inside the bounds");
        assert!(!b.contains(pos2(100.0, 110.0)), "nothing below the stem point");
        let turned = ParamSet { rot: 1, ..p };
        assert!(
            param_set_bbox(&turned).contains(pos2(100.0 + STEM, 100.0)),
            "a quarter turn lays the stem to the right"
        );
    }

    /// Directives draw no names: the built-in definitions have no name text (no class name `{value}`, no "DP" tag)
    /// and no sample default; the Parameter Set's only text is its "i".
    #[test]
    fn the_built_in_directives_have_no_name_texts() {
        for name in [PARAM_SET, NO_ERC, DIFF_PAIR] {
            let d = builtin_def(name).unwrap();
            let texts: Vec<&str> = d
                .graphics
                .iter()
                .filter_map(|g| match g {
                    SymGraphic::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(texts, if name == PARAM_SET { vec!["i"] } else { vec![] }, "{name}");
            assert!(d.default_value.is_empty(), "{name}");
        }
    }

    /// Format 2 added the class name and the "DP" tag to edited definitions: exactly those go, with the class sample; a
    /// text the user drew, or the tag moved by the user, stays.
    #[test]
    fn stripping_takes_out_only_the_auto_texts() {
        let mut ps = builtin_def(PARAM_SET).unwrap();
        let shapes = ps.graphics.clone();
        ps.graphics.push(auto_text(PARAM_SET).unwrap());
        ps.default_value = CLASS_SAMPLE.into();
        assert!(strip_auto_texts(&mut ps));
        assert_eq!(ps.graphics, shapes);
        assert!(ps.default_value.is_empty());
        assert!(!strip_auto_texts(&mut ps), "nothing left to take out");
        let user = SymGraphic::Text {
            pos: [0.0, -7.0],
            text: "i".into(),
            size: 8.0,
            align: TextAlign::CenterBottom,
            style: None,
            part: 0,
            rot: 0,
            upright: false,
        };
        let moved = SymGraphic::Text {
            pos: [30.0, 3.0],
            text: DP_TAG.into(),
            size: 8.0,
            align: TextAlign::LeftCenter,
            style: None,
            part: 0,
            rot: 0,
            upright: false,
        };
        let mut dp = blank(DIFF_PAIR);
        dp.graphics = vec![user.clone(), auto_text(DIFF_PAIR).unwrap(), moved.clone()];
        assert!(strip_auto_texts(&mut dp));
        assert_eq!(dp.graphics, vec![user, moved]);
        let mut no_erc = builtin_def(NO_ERC).unwrap();
        assert!(!strip_auto_texts(&mut no_erc));
    }

    /// A user `{value}` text keeps the Parameter Set's default value.
    #[test]
    fn a_user_value_text_keeps_the_default() {
        let mut ps = blank(PARAM_SET);
        ps.default_value = CLASS_SAMPLE.into();
        ps.graphics.push(SymGraphic::Text {
            pos: [20.0, 0.0],
            text: "{value}".into(),
            size: 8.0,
            align: TextAlign::LeftCenter,
            style: None,
            part: 0,
            rot: 0,
            upright: false,
        });
        strip_auto_texts(&mut ps);
        assert_eq!(ps.default_value, CLASS_SAMPLE);
        assert_eq!(ps.graphics.len(), 1);
    }

    /// The sheet paints no name for a Parameter Set (whatever its class) or a Differential Pair mark: the only text is
    /// the Parameter Set's "i".
    #[test]
    fn the_sheet_draws_no_text_for_a_directive() {
        let ctx = eframe::egui::Context::default();
        crate::ui_kit::setup_fonts(&ctx);
        let out = ctx.run(Default::default(), |ctx| {
            let pt = ctx.layer_painter(eframe::egui::LayerId::background());
            let v = View {
                origin: pos2(0.0, 0.0),
                zoom: 2.0,
            };
            let c = SchColors::new(&Sheet::default());
            let ps = ParamSet {
                locked: false,
                pos: [100.0, 100.0],
                rot: 0,
                class: "Power".into(),
            };
            let m = DiffPairMark {
                locked: false,
                pos: [150.0, 100.0],
                rot: 0,
            };
            for pass in [Pass::Fill, Pass::Line, Pass::Text] {
                draw_param_set(&pt, &v, &ps, &builtin_def(PARAM_SET).unwrap(), &c, pass);
                draw_diff_mark(&pt, &v, &m, &builtin_def(DIFF_PAIR).unwrap(), &c, pass);
            }
        });
        let shapes: Vec<_> = out.shapes.iter().map(|s| &s.shape).collect();
        assert!(!shapes.is_empty(), "the drawings are painted");
        let texts: Vec<String> = shapes
            .iter()
            .filter_map(|s| match s {
                eframe::egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec!["i".to_string()], "no class name, no tag");
    }

    #[test]
    fn settling_moves_a_stem_onto_a_wire_only_when_one_is_near() {
        let mut s = Sheet::default();
        s.wires.push(wire(&[[0.0, 10.0], [40.0, 10.0]]));
        s.param_sets.push(ParamSet {
            locked: false,
            pos: [20.0, 11.0],
            rot: 0,
            class: "P".into(),
        });
        s.param_sets.push(ParamSet {
            locked: false,
            pos: [20.0, 30.0],
            rot: 0,
            class: "P".into(),
        });
        settle_on_wire(&mut s, Sel::ParamSet(0));
        settle_on_wire(&mut s, Sel::ParamSet(1));
        assert_eq!(s.param_sets[0].pos, [20.0, 10.0], "snapped onto the wire");
        assert_eq!(s.param_sets[1].pos, [20.0, 30.0], "far from any wire: stays");
    }

    #[test]
    fn snaps_to_the_nearest_wire_segment() {
        let mut s = Sheet::default();
        s.wires.push(wire(&[[0.0, 10.0], [40.0, 10.0]]));
        assert_eq!(snap_to_wires(&s, pos2(20.0, 11.0), SNAP), Some(pos2(20.0, 10.0)));
        assert_eq!(snap_to_wires(&s, pos2(42.0, 12.0), SNAP), Some(pos2(40.0, 10.0)), "the end of the segment");
        assert_eq!(snap_to_wires(&s, pos2(20.0, 20.0), SNAP), None, "too far from any wire");
    }

    #[test]
    fn a_single_point_wire_snaps_too() {
        let mut s = Sheet::default();
        s.wires.push(wire(&[[5.0, 5.0]]));
        assert_eq!(snap_to_wires(&s, pos2(6.0, 5.0), SNAP), Some(pos2(5.0, 5.0)));
    }

    #[test]
    fn the_nearer_of_two_wires_wins() {
        let mut s = Sheet::default();
        s.wires.push(wire(&[[0.0, 10.0], [40.0, 10.0]]));
        s.wires.push(wire(&[[0.0, 12.0], [40.0, 12.0]]));
        assert_eq!(snap_to_wires(&s, pos2(10.0, 11.5), SNAP), Some(pos2(10.0, 12.0)));
    }

    #[test]
    fn the_class_name_does_not_change_the_bounds() {
        let short = ParamSet {
            locked: false,
            pos: [0.0, 0.0],
            rot: 0,
            class: "A".into(),
        };
        let long = ParamSet {
            locked: false,
            pos: [0.0, 0.0],
            rot: 0,
            class: "A very long class name".into(),
        };
        assert_eq!(param_set_bbox(&long), param_set_bbox(&short), "no name is drawn, so none takes room");
    }

    #[test]
    fn a_diff_mark_is_hit_near_its_stem() {
        let m = DiffPairMark {
            locked: false,
            pos: [50.0, 50.0],
            rot: 0,
        };
        let b = diff_mark_bbox(&m);
        assert!(hit(b, pos2(52.0, 48.0), 2.0), "the middle of the stem");
        assert!(!hit(b, pos2(50.0, 80.0), 2.0));
    }
}
