//! Tests of the schematic geometry that need the editor's helpers (the hit-tests, the view).

use crate::model::*;
use crate::sheet_geom::geom::*;
use emath::{pos2, vec2, Pos2, Rect, Vec2};

#[cfg(test)]
mod tests {
    use super::*;

    /// The screen rect of world box `bb` with the view `offset` (relative to `rect.min`) and `zoom`.
    fn on_screen(rect: Rect, offset: Vec2, zoom: f32, bb: Rect) -> Rect {
        Rect::from_min_max(rect.min + offset + bb.min.to_vec2() * zoom, rect.min + offset + bb.max.to_vec2() * zoom)
    }

    #[test]
    fn inset_fit_centres_the_box_between_the_bars_with_equal_gaps() {
        let rect = Rect::from_min_size(pos2(300.0, 100.0), vec2(900.0, 560.0));
        let (top, bottom) = (crate::canvas::hud::TOP_ROOM, 80.0);
        // A box wider than tall and one taller than wide: either way the gaps above and below are equal.
        for bb in [
            Rect::from_min_size(pos2(-10.0, 5.0), vec2(100.0, 50.0)),
            Rect::from_min_size(pos2(0.0, 0.0), vec2(80.0, 75.0)),
        ] {
            let (mut off, mut z) = (Vec2::ZERO, 1.0);
            fit_rect_inset(&mut off, &mut z, rect, top, bottom, bb, 2.0);
            let s = on_screen(rect, off, z, bb);
            let free = free_rect(rect, top, bottom);
            let (above, below) = (s.min.y - free.min.y, free.max.y - s.max.y);
            assert!((above - below).abs() < 1e-3, "gaps {above} / {below}");
            // never under the tool bar or the boxes at the bottom
            assert!(s.min.y >= rect.min.y + top - 1e-3 && s.max.y <= rect.max.y - bottom + 1e-3, "{s:?} in {rect:?}");
            assert!((s.center().x - rect.center().x).abs() < 1e-3);
        }
    }

    #[test]
    fn inset_fit_without_insets_is_the_plain_fit_and_a_tiny_canvas_keeps_the_whole_rect() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(400.0, 300.0));
        let bb = Rect::from_min_size(pos2(0.0, 0.0), vec2(40.0, 30.0));
        let (mut a, mut za) = (Vec2::ZERO, 1.0);
        let (mut b, mut zb) = (Vec2::ZERO, 1.0);
        fit_rect(&mut a, &mut za, rect, bb, 2.0);
        fit_rect_inset(&mut b, &mut zb, rect, 0.0, 0.0, bb, 2.0);
        assert!((a - b).length() < 1e-3 && (za - zb).abs() < 1e-6);
        let tiny = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 60.0));
        assert_eq!(free_rect(tiny, 50.0, 50.0), tiny);
    }

    #[test]
    fn a_part_of_a_multi_part_symbol_has_only_its_own_pins_and_common_ones() {
        let pin = |number: &str, y: f32, part: u8| PinDef {
            number: number.into(),
            name: String::new(),
            ptype: PinType::Passive,
            pos: [0.0, y],
            len: 10.0,
            dir: 2,
            show_number: true,
            show_name: false,
            part,
        };
        let mut def = builtin_symbol("Resistor").unwrap();
        def.parts = 2;
        def.pins = vec![pin("1", 0.0, 1), pin("2", 10.0, 2), pin("3", 20.0, 0)];
        let mut s = Sheet {
            parts: vec![Part {
                uid: 0,
                symbol: "Resistor".into(),
                pos: [0.0, 0.0],
                rot: 0,
                designator: "U1".into(),
                value: String::new(),
                description: String::new(),
                component: String::new(),
                mirror_x: false,
                mirror_y: false,
                part: 2,
                params: vec![],
                ..Default::default()
            }],
            ..Sheet::default()
        };
        s.symbols.insert("Resistor".into(), def);
        // Part 2 of U1: its pin 2 and the common pin 3, in definition order.
        let at: Vec<f32> = pins_world(&s, &s.parts[0]).iter().map(|q| q.y).collect();
        assert_eq!(at, vec![10.0, 20.0]);
        s.parts[0].part = 0;
        assert_eq!(pins_world(&s, &s.parts[0]).len(), 3, "the whole symbol shows every pin");
    }

    fn resistor_sheet(x: f32, y: f32, rot: u8) -> Sheet {
        let part = Part {
            uid: 0,
            symbol: "Resistor".into(),
            pos: [x, y],
            rot,
            designator: "R1".into(),
            value: "10k".into(),
            description: String::new(),
            component: String::new(),
            mirror_x: false,
            mirror_y: false,
            part: 0,
            params: vec![],
            ..Default::default()
        };
        let mut s = Sheet {
            parts: vec![part],
            ..Sheet::default()
        };
        s.ensure_defs();
        s
    }

    fn pins_of(s: &Sheet) -> Vec<Pos2> {
        pins_world(s, &s.parts[0])
    }

    #[test]
    fn resistor_pins_at_rotation_zero() {
        assert_eq!(pins_of(&resistor_sheet(100.0, 100.0, 0)), vec![pos2(80.0, 100.0), pos2(120.0, 100.0)]);
    }

    #[test]
    fn resistor_pins_at_quarter_turn() {
        assert_eq!(pins_of(&resistor_sheet(100.0, 100.0, 1)), vec![pos2(100.0, 80.0), pos2(100.0, 120.0)]);
    }

    #[test]
    fn resistor_pins_at_half_turn_swap_ends() {
        assert_eq!(pins_of(&resistor_sheet(100.0, 100.0, 2)), vec![pos2(120.0, 100.0), pos2(80.0, 100.0)]);
    }

    #[test]
    fn seg_dist_perpendicular_to_middle() {
        assert_eq!(seg_dist(pos2(5.0, 3.0), pos2(0.0, 0.0), pos2(10.0, 0.0)), 3.0);
    }

    #[test]
    fn seg_dist_on_the_segment_is_zero() {
        assert_eq!(seg_dist(pos2(4.0, 0.0), pos2(0.0, 0.0), pos2(10.0, 0.0)), 0.0);
    }

    #[test]
    fn seg_dist_beyond_an_end_uses_the_endpoint() {
        // Past b = (10, 0): distance to (14, 0) is 4.
        assert_eq!(seg_dist(pos2(14.0, 0.0), pos2(0.0, 0.0), pos2(10.0, 0.0)), 4.0);
        // Before a = (0, 0): 3-4-5 triangle gives 5.
        assert_eq!(seg_dist(pos2(-4.0, 3.0), pos2(0.0, 0.0), pos2(10.0, 0.0)), 5.0);
    }

    #[test]
    fn seg_dist_zero_length_segment_is_point_distance() {
        assert_eq!(seg_dist(pos2(5.0, 6.0), pos2(2.0, 2.0), pos2(2.0, 2.0)), 5.0);
    }

    #[test]
    fn snap_rounds_to_nearest_grid_point() {
        assert_eq!(snap(pos2(12.4, 7.6), 10.0), pos2(10.0, 10.0));
        assert_eq!(snap(pos2(-12.4, 14.9), 10.0), pos2(-10.0, 10.0));
        // The grid through a centre point: lines at origin + n * g.
        assert_eq!(snap_to(pos2(12.4, 7.6), 10.0, pos2(5.0, 5.0)), pos2(15.0, 5.0));
        assert_eq!(snap_to(pos2(-2.0, 0.0), 10.0, pos2(0.0, 0.0)), pos2(0.0, 0.0));
    }
}
