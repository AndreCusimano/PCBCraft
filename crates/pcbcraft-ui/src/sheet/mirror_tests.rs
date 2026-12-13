//! Tests of the rotate and mirror of the schematic selection: the turn's sense and centre (snapped to the grid), the
//! mirror of parts (their pins reflect, their flags and turn follow), of wires and junctions, and of directives.

use super::geom::pins_world;
use super::selection::{self, mirror_pt, turn_about, turn_centre};
use super::{Sel, SheetState};
use crate::model::*;
use eframe::egui::{pos2, Pos2};

fn res(x: f32, y: f32) -> Part {
    Part {
        symbol: "Resistor".into(),
        pos: [x, y],
        designator: "R1".into(),
        value: "10k".into(),
        ..Default::default()
    }
}

/// A sheet with one resistor at (100, 100) and a 10-unit grid.
fn sheet_with_resistor() -> Sheet {
    let mut s = Sheet {
        parts: vec![res(100.0, 100.0)],
        grid: 10.0,
        ..Sheet::default()
    };
    s.ensure_defs();
    s
}

fn wire(points: Vec<[f32; 2]>) -> Wire {
    Wire {
        color: None,
        locked: false,
        width: Default::default(),
        net_no: 0,
        points,
    }
}

fn junction(x: f32, y: f32) -> Junction {
    Junction::at([x, y])
}

/// Points rounded to 1/100 unit and sorted, so two sets of points compare whatever their order.
fn sorted(v: Vec<Pos2>) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = v.iter().map(|p| ((p.x * 100.0).round() as i64, (p.y * 100.0).round() as i64)).collect();
    out.sort();
    out
}

#[test]
fn a_group_turns_counter_clockwise_about_its_centre_snapped_to_the_grid() {
    let mut s = Sheet {
        grid: 10.0,
        junctions: vec![junction(13.0, 0.0), junction(33.0, 0.0)],
        ..Sheet::default()
    };
    let set = [Sel::Junction(0), Sel::Junction(1)];
    // The bounds' centre is (23, 0); snapped to the 10-unit grid it is (20, 0).
    assert_eq!(turn_centre(&s, &set, Pos2::ZERO), Some(pos2(20.0, 0.0)));
    let c = turn_centre(&s, &set, Pos2::ZERO).unwrap();
    assert!(turn_about(&mut s, &set, c));
    // The point on the left of the centre goes down the screen, the point on its right goes up: counter-clockwise.
    assert_eq!(s.junctions[0].pos, [20.0, 7.0]);
    assert_eq!(s.junctions[1].pos, [20.0, -13.0]);
}

#[test]
fn a_lone_wire_turns_about_the_centre_of_its_points() {
    let mut s = Sheet {
        grid: 10.0,
        wires: vec![wire(vec![[0.0, 0.0], [40.0, 0.0]])],
        ..Sheet::default()
    };
    let mut st = SheetState::new();
    st.sel = Sel::Wire(0);
    assert!(selection::rotate_selection(&mut s, &mut st));
    assert_eq!(s.wires[0].points, vec![[20.0, 20.0], [20.0, -20.0]]);
}

#[test]
fn a_lone_part_turns_once_counter_clockwise_about_its_anchor() {
    let mut s = sheet_with_resistor();
    let mut st = SheetState::new();
    st.sel = Sel::Part(0);
    assert!(super::edit::rotate_selected(&mut s, &mut st));
    assert_eq!(s.parts[0].rot, 3);
    assert_eq!((s.parts[0].mirror_x, s.parts[0].mirror_y), (false, false));
}

#[test]
fn a_mirrored_part_has_its_pins_where_the_mirror_of_its_pins_is() {
    // Every turn and both axes: the pins after a mirror are the mirror of the pins before, about the centre of the
    // part's bounds (the mirror keeps the turn and flips the symbol's own frame).
    for rot in 0..4u8 {
        for axis in [MirrorAxis::X, MirrorAxis::Y] {
            let mut s = sheet_with_resistor();
            s.parts[0].rot = rot;
            let mut st = SheetState::new();
            st.sel = Sel::Part(0);
            let before = pins_world(&s, &s.parts[0]);
            let c = turn_centre(&s, &[Sel::Part(0)], st.grid_origin(&s)).expect("a part has bounds");
            assert!(selection::mirror_selection(&mut s, &mut st, axis));
            let after = pins_world(&s, &s.parts[0]);
            let expected: Vec<Pos2> = before.iter().map(|p| mirror_pt(*p, c, axis)).collect();
            assert_eq!(sorted(after), sorted(expected), "rot {rot} axis {axis:?}");
        }
    }
}

#[test]
fn a_mirror_sets_its_flag_and_takes_the_opposite_turn() {
    let mut s = sheet_with_resistor();
    s.parts[0].rot = 1;
    let mut st = SheetState::new();
    st.sel = Sel::Part(0);
    assert!(selection::mirror_selection(&mut s, &mut st, MirrorAxis::X));
    assert_eq!((s.parts[0].rot, s.parts[0].mirror_x, s.parts[0].mirror_y), (3, true, false));
    assert!(selection::mirror_selection(&mut s, &mut st, MirrorAxis::Y));
    assert_eq!((s.parts[0].rot, s.parts[0].mirror_x, s.parts[0].mirror_y), (1, true, true));
    // Undo is one step per mirror.
    assert_eq!(st.undo.len(), 2);
}

#[test]
fn a_mirror_of_a_wire_group_reflects_its_points_about_their_centre() {
    let mut s = Sheet {
        grid: 10.0,
        junctions: vec![junction(0.0, 10.0), junction(20.0, 10.0)],
        wires: vec![wire(vec![[0.0, 10.0], [20.0, 10.0]])],
        ..Sheet::default()
    };
    let mut st = SheetState::new();
    st.multi = vec![Sel::Junction(0), Sel::Junction(1), Sel::Wire(0)];
    st.sel = Sel::Wire(0);
    assert!(selection::mirror_selection(&mut s, &mut st, MirrorAxis::X));
    assert_eq!(s.junctions[0].pos, [20.0, 10.0]);
    assert_eq!(s.junctions[1].pos, [0.0, 10.0]);
    assert_eq!(s.wires[0].points, vec![[20.0, 10.0], [0.0, 10.0]]);
    // Y about the same centre (y = 10) leaves the row where it is.
    assert!(selection::mirror_selection(&mut s, &mut st, MirrorAxis::Y));
    assert_eq!(s.junctions[0].pos, [20.0, 10.0]);
}

#[test]
fn a_mirrored_directive_reverses_its_direction_and_keeps_its_stem_side() {
    let mut s = Sheet {
        grid: 10.0,
        param_sets: vec![ParamSet {
            locked: false,
            pos: [20.0, 10.0],
            rot: 0,
            class: String::new(),
        }],
        ..Sheet::default()
    };
    let mut st = SheetState::new();
    st.sel = Sel::ParamSet(0);
    // A lone directive mirrors about its own bounds: its direction (+x at rot 0) points the other way.
    assert!(selection::mirror_selection(&mut s, &mut st, MirrorAxis::X));
    assert_eq!(s.param_sets[0].rot, 2);
    assert!(selection::mirror_selection(&mut s, &mut st, MirrorAxis::Y));
    assert_eq!(s.param_sets[0].rot, 2, "a mirror across the horizontal keeps a horizontal direction");
}

#[test]
fn an_old_part_flag_loads_as_mirror_x_and_the_migration_renames_it() {
    let part: Part = serde_json::from_str(r#"{"symbol":"Resistor","pos":[0,0],"rot":0,"designator":"R1","value":"","mirror":true}"#).expect("an old part");
    assert!(part.mirror_x && !part.mirror_y);
    let mut sheet: serde_json::Value =
        serde_json::from_str(r#"{"parts":[{"symbol":"R","pos":[0,0],"rot":0,"mirror":true},{"symbol":"C","pos":[0,0],"rot":0}]}"#).unwrap();
    crate::model::migrate_sheet_v39_v40(&mut sheet);
    let parts = sheet["parts"].as_array().unwrap();
    assert_eq!(parts[0]["mirror_x"], serde_json::Value::Bool(true));
    assert!(parts[0].get("mirror").is_none());
    assert!(parts[1].get("mirror_x").is_none(), "a part without the flag is left alone");
    assert_eq!(crate::model::WORKSPACE_FORMAT, 40);
}
