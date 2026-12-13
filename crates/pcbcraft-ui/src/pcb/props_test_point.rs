//! The Test Point section of a board component's Properties: a test point placed from the schematic
//! (`model::test_point`) changes its side, its shape (Round / Square / Rectangle) and its size here. The side is the
//! component's side; a shape or size is another generated footprint ("TP-Rect-1.50x1.00"), which the app swaps in
//! (`PcbState::fp_pick`, the Footprint combo's path), so the linked part takes it too.

use crate::model::test_point::{TpShape, TpSpec, MAX_MM, MIN_MM};
use crate::model::Footprint;
use crate::ui_kit::mixed::MixedF32;
use crate::ui_kit::{self, section_mem};
use eframe::egui::{self, Rect, Ui};

/// Where a control of the section was drawn last (egui temporary memory, for the pointer-driven tests).
fn note(ui: &Ui, key: &str, r: Rect) {
    ui.data_mut(|d| d.insert_temp(egui::Id::new(("tp_props", key)), r));
}

/// One edit of the section.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TpEdit {
    Shape(TpShape),
    /// Diameter (Round), side (Square) or width (Rectangle), mm.
    Width(f64),
    /// Height of a rectangle, mm.
    Height(f64),
}

/// The spec after `edit`. A round or square one turned into a rectangle starts square (its height is its width).
pub fn apply(spec: TpSpec, edit: TpEdit) -> TpSpec {
    let s = match edit {
        TpEdit::Shape(shape) => TpSpec {
            shape,
            h: if shape == TpShape::Rect && spec.shape != TpShape::Rect {
                spec.w
            } else {
                spec.h
            },
            ..spec
        },
        TpEdit::Width(w) => TpSpec { w, ..spec },
        TpEdit::Height(h) => TpSpec { h, ..spec },
    };
    s.normalized()
}

/// The label of the first size row of a shape.
fn width_label(shape: TpShape) -> &'static str {
    match shape {
        TpShape::Round => "Diameter",
        TpShape::Square => "Size",
        TpShape::Rect => "Width",
    }
}

/// The section, for the test point footprint `f` of shape and size `spec`. A side change is made on `f` (true is
/// returned); a new shape or size asks the app for its footprint in `pick` (footprint uid, footprint name).
pub fn section(ui: &mut Ui, f: &mut Footprint, spec: TpSpec, mm: bool, pick: &mut Option<(u64, String)>) -> bool {
    if !section_mem(ui, "Component › Test Point", "Test Point") {
        return false;
    }
    let mut changed = false;
    // A locked component is not flipped (as the Side row of Location).
    ui.add_enabled_ui(!f.locked, |ui| {
        ui_kit::prop_row(ui, "Side", |ui| {
            let cur = if f.bottom { "Bottom" } else { "Top" };
            let r = ui_kit::combo(ui, "tp_side", cur, ui_kit::ComboW::Medium, |ui| {
                let mut bottom = f.bottom;
                for (v, label) in [(false, "Top"), (true, "Bottom")] {
                    let r = ui.selectable_value(&mut bottom, v, label);
                    note(ui, label, r.rect);
                }
                if bottom != f.bottom {
                    f.bottom = bottom;
                    changed = true;
                }
            });
            note(ui, "side", r.response.rect);
        });
    });
    let mut edit = None;
    ui_kit::prop_row(ui, "Shape", |ui| {
        let r = ui_kit::combo(ui, "tp_shape", spec.shape.label(), ui_kit::ComboW::Medium, |ui| {
            for s in TpShape::ALL {
                let r = ui.selectable_label(s == spec.shape, s.label());
                note(ui, s.label(), r.rect);
                if r.clicked() && s != spec.shape {
                    edit = Some(TpEdit::Shape(s));
                }
            }
        });
        note(ui, "shape", r.response.rect);
    });
    // Sizes in the board's units; typed values are kept in range.
    let (k, suffix, decimals) = if mm { (1.0, " mm", 2) } else { (1.0 / 0.0254, " mil", 1) };
    let range = ((MIN_MM * k) as f32, (MAX_MM * k) as f32);
    let size_row = |ui: &mut Ui, label: &str, id: &str, v: f64| -> Option<f64> {
        let mut out = None;
        ui_kit::prop_row(ui, label, |ui| {
            note(ui, id, ui.max_rect());
            out = MixedF32::new(id, Some((v * k) as f32))
                .suffix(suffix)
                .decimals(decimals)
                .range(range.0, range.1)
                .show(ui)
                .map(|x| x as f64 / k);
        });
        out
    };
    if let Some(w) = size_row(ui, width_label(spec.shape), "tp_width", spec.w) {
        edit = Some(TpEdit::Width(w));
    }
    if spec.shape == TpShape::Rect {
        if let Some(h) = size_row(ui, "Height", "tp_height", spec.h) {
            edit = Some(TpEdit::Height(h));
        }
    }
    if let Some(e) = edit {
        let name = apply(spec, e).name();
        if name != f.footprint {
            *pick = Some((f.uid, name));
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2};

    fn frame(ctx: &egui::Context, f: &mut Footprint, pick: &mut Option<(u64, String)>, events: Vec<Event>) -> bool {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 600.0))),
            events,
            ..Default::default()
        };
        let mut changed = false;
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let spec = TpSpec::parse(&f.footprint).expect("a test point footprint");
                changed |= section(ui, f, spec, true, pick);
            });
        });
        changed
    }

    fn at(ctx: &egui::Context, key: &str) -> Rect {
        ctx.data(|d| d.get_temp::<Rect>(egui::Id::new(("tp_props", key))))
            .unwrap_or_else(|| panic!("{key} was not drawn"))
    }

    fn press(p: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    /// A click at `p`: true when a frame of it changed the footprint.
    fn click(ctx: &egui::Context, f: &mut Footprint, pick: &mut Option<(u64, String)>, p: Pos2) -> bool {
        let mut changed = frame(ctx, f, pick, vec![Event::PointerMoved(p)]);
        changed |= frame(ctx, f, pick, vec![press(p, true)]);
        changed |= frame(ctx, f, pick, vec![press(p, false)]);
        changed | frame(ctx, f, pick, vec![])
    }

    fn footprint(name: &str) -> Footprint {
        Footprint {
            uid: 5,
            footprint: name.into(),
            designator: "TP1".into(),
            comment: String::new(),
            pos: [crate::units::Nm::ZERO; 2],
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
            pad_connect: vec![],
            pad_classes: vec![],
        }
    }

    fn ctx() -> egui::Context {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        ctx
    }

    #[test]
    fn typing_a_diameter_asks_for_the_footprint_of_that_size() {
        let ctx = ctx();
        let mut f = footprint("TP-Round-1.00");
        let mut pick = None;
        frame(&ctx, &mut f, &mut pick, vec![]);
        let field = at(&ctx, "tp_width");
        click(&ctx, &mut f, &mut pick, pos2(field.left() + 30.0, field.center().y));
        let select_all = Event::Key {
            key: Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        };
        frame(&ctx, &mut f, &mut pick, vec![select_all, Event::Text("1.5".into())]);
        frame(
            &ctx,
            &mut f,
            &mut pick,
            vec![Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        frame(&ctx, &mut f, &mut pick, vec![]);
        assert_eq!(pick, Some((5, "TP-Round-1.50".to_string())));
        assert_eq!(f.footprint, "TP-Round-1.00", "the app swaps the footprint (one undo step), not the panel");
    }

    #[test]
    fn the_shape_combo_turns_a_round_test_point_into_a_rectangle() {
        let ctx = ctx();
        let mut f = footprint("TP-Round-1.20");
        let mut pick = None;
        frame(&ctx, &mut f, &mut pick, vec![]);
        click(&ctx, &mut f, &mut pick, at(&ctx, "shape").center());
        click(&ctx, &mut f, &mut pick, at(&ctx, "Rectangle").center());
        assert_eq!(pick, Some((5, "TP-Rect-1.20x1.20".to_string())));
        // A rectangle has a Height row; a round one does not.
        let mut rect = footprint("TP-Rect-1.20x0.80");
        frame(&ctx, &mut rect, &mut None, vec![]);
        frame(&ctx, &mut rect, &mut None, vec![]);
        assert!(ctx.data(|d| d.get_temp::<Rect>(egui::Id::new(("tp_props", "tp_height")))).is_some());
    }

    #[test]
    fn the_side_combo_flips_the_test_point_and_a_locked_one_stays() {
        let ctx = ctx();
        let mut f = footprint("TP-Round-1.00");
        let mut pick = None;
        frame(&ctx, &mut f, &mut pick, vec![]);
        click(&ctx, &mut f, &mut pick, at(&ctx, "side").center());
        let changed = click(&ctx, &mut f, &mut pick, at(&ctx, "Bottom").center());
        assert!(changed && f.bottom, "on the bottom now");
        assert_eq!(pick, None, "the same footprint");
        let mut locked = Footprint {
            locked: true,
            ..footprint("TP-Round-1.00")
        };
        let ctx = self::ctx();
        frame(&ctx, &mut locked, &mut pick, vec![]);
        click(&ctx, &mut locked, &mut pick, at(&ctx, "side").center());
        assert!(!locked.bottom, "a locked test point is not flipped");
    }

    const ROUND: TpSpec = TpSpec {
        shape: TpShape::Round,
        w: 1.0,
        h: 1.0,
    };

    #[test]
    fn a_shape_change_keeps_the_size_and_a_rectangle_starts_square() {
        let sq = apply(ROUND, TpEdit::Shape(TpShape::Square));
        assert_eq!(sq.name(), "TP-Square-1.00");
        let rect = apply(TpSpec { w: 1.5, h: 1.5, ..ROUND }, TpEdit::Shape(TpShape::Rect));
        assert_eq!(rect.name(), "TP-Rect-1.50x1.50");
        let back = apply(
            TpSpec {
                shape: TpShape::Rect,
                w: 2.0,
                h: 0.8,
            },
            TpEdit::Shape(TpShape::Round),
        );
        assert_eq!(back.name(), "TP-Round-2.00", "round again: the width is the diameter");
    }

    #[test]
    fn sizes_change_the_footprint_name_and_stay_in_range() {
        assert_eq!(apply(ROUND, TpEdit::Width(1.5)).name(), "TP-Round-1.50");
        let rect = TpSpec {
            shape: TpShape::Rect,
            w: 2.0,
            h: 1.0,
        };
        assert_eq!(apply(rect, TpEdit::Height(0.6)).name(), "TP-Rect-2.00x0.60");
        assert_eq!(apply(rect, TpEdit::Width(500.0)).w, MAX_MM);
        assert_eq!(apply(ROUND, TpEdit::Height(3.0)).name(), "TP-Round-1.00", "a round one has one size");
    }
}
