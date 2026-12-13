//! Tests of the Parameter Set and Differential Pair directives on the sheet: placing them on wires, selecting,
//! turning, duplicating, deleting and copying them.

use super::obj_ops::{self, Click};
use super::selection;
use super::{ObjTool, Sel, SheetState, Tool};
use crate::model::*;
use eframe::egui::{pos2, vec2, Pos2};

fn click_at(s: &mut Sheet, st: &mut SheetState, k: ObjTool, p: Pos2) -> bool {
    obj_ops::click(
        s,
        st,
        k,
        Click {
            p,
            raw: p,
            grid: 10.0,
            reach: 3.0,
            rot: 0,
        },
    )
}

fn wire_sheet() -> Sheet {
    let mut s = Sheet::default();
    s.wires.push(Wire {
        color: None,
        locked: false,
        width: Default::default(),
        net_no: 0,
        points: vec![[0.0, 10.0], [40.0, 10.0]],
    });
    s
}

#[test]
fn placing_a_parameter_set_puts_its_stem_on_the_wire_under_the_pointer() {
    let mut s = wire_sheet();
    let mut st = SheetState::new();
    st.set_tool(Tool::Obj(ObjTool::ParamSet));
    assert!(click_at(&mut s, &mut st, ObjTool::ParamSet, pos2(20.5, 11.0)));
    // The stem lands on the wire, under the pointer's x (the wire is not on the grid here).
    assert_eq!(
        s.param_sets,
        vec![ParamSet {
            locked: false,
            pos: [20.5, 10.0],
            rot: 0,
            class: String::new()
        }]
    );
    assert_eq!(st.sel, Sel::ParamSet(0));
}

#[test]
fn placing_a_diff_mark_away_from_any_wire_keeps_the_grid_point() {
    let mut s = wire_sheet();
    let mut st = SheetState::new();
    assert!(click_at(&mut s, &mut st, ObjTool::DiffPairMark, pos2(20.0, 50.0)));
    assert_eq!(
        s.diff_marks,
        vec![DiffPairMark {
            locked: false,
            pos: [20.0, 50.0],
            rot: 0
        }]
    );
    assert_eq!(st.sel, Sel::DiffPairMark(0));
}

#[test]
fn a_directive_is_hit_on_its_flag_and_its_stem() {
    let mut s = wire_sheet();
    s.param_sets.push(ParamSet {
        locked: false,
        pos: [20.0, 10.0],
        rot: 0,
        class: "Power".into(),
    });
    s.diff_marks.push(DiffPairMark {
        locked: false,
        pos: [100.0, 10.0],
        rot: 0,
    });
    let all = [true; 12];
    assert_eq!(crate::sheet::geom_hit::hit(&s, pos2(20.0, 5.0), 2.0, &all), Sel::ParamSet(0));
    assert_eq!(crate::sheet::geom_hit::hit(&s, pos2(100.0, 5.0), 2.0, &all), Sel::DiffPairMark(0));
    assert_eq!(crate::sheet::geom_hit::hit(&s, pos2(60.0, 60.0), 2.0, &all), Sel::None);
}

#[test]
fn space_turns_a_selected_directive_about_its_stem() {
    let mut s = wire_sheet();
    s.param_sets.push(ParamSet {
        locked: false,
        pos: [20.0, 10.0],
        rot: 0,
        class: String::new(),
    });
    let mut st = SheetState::new();
    st.sel = Sel::ParamSet(0);
    assert!(obj_ops::rotate(&mut s, &mut st));
    assert_eq!(s.param_sets[0].rot, 3, "one Space: a quarter turn counter-clockwise");
    assert!(obj_ops::rotate(&mut s, &mut st));
    assert!(obj_ops::rotate(&mut s, &mut st));
    assert!(obj_ops::rotate(&mut s, &mut st));
    assert_eq!(s.param_sets[0].rot, 0, "four quarter turns come back");
}

#[test]
fn a_moved_selection_turns_the_directive_with_the_group() {
    let mut s = wire_sheet();
    s.diff_marks.push(DiffPairMark {
        locked: false,
        pos: [20.0, 30.0],
        rot: 0,
    });
    s.param_sets.push(ParamSet {
        locked: false,
        pos: [60.0, 30.0],
        rot: 0,
        class: String::new(),
    });
    let set = [Sel::DiffPairMark(0), Sel::ParamSet(0)];
    let c = selection::turn_centre(&s, &set, eframe::egui::Pos2::ZERO).unwrap();
    assert!(selection::turn_about(&mut s, &set, c));
    assert_eq!(s.diff_marks[0].rot, 3, "counter-clockwise");
    assert_eq!(s.param_sets[0].rot, 3, "counter-clockwise");
}

#[test]
fn duplicate_and_delete_work_like_no_erc() {
    let mut s = wire_sheet();
    s.param_sets.push(ParamSet {
        locked: false,
        pos: [20.0, 10.0],
        rot: 0,
        class: "Power".into(),
    });
    let mut st = SheetState::new();
    st.sel = Sel::ParamSet(0);
    assert!(obj_ops::duplicate(&mut s, &mut st));
    assert_eq!(s.param_sets.len(), 2);
    assert_eq!(s.param_sets[1].class, "Power", "the copy keeps its class");
    assert_eq!(st.sel, Sel::ParamSet(1));
    assert!(obj_ops::remove(&mut s, Sel::ParamSet(0)));
    assert_eq!(s.param_sets.len(), 1);
}

#[test]
fn copy_and_paste_carry_the_class_and_the_mark() {
    let mut s = wire_sheet();
    s.param_sets.push(ParamSet {
        locked: false,
        pos: [20.0, 10.0],
        rot: 1,
        class: "Power".into(),
    });
    s.diff_marks.push(DiffPairMark {
        locked: false,
        pos: [30.0, 10.0],
        rot: 0,
    });
    let clip = selection::extract(&s, &[Sel::ParamSet(0), Sel::DiffPairMark(0)]);
    assert_eq!(clip.param_sets.len(), 1);
    assert_eq!(clip.diff_marks.len(), 1);
    let mut dest = Sheet::default();
    let placed = selection::append(&mut dest, &clip, vec2(10.0, 0.0), &[]);
    assert!(placed.contains(&Sel::ParamSet(0)) && placed.contains(&Sel::DiffPairMark(0)));
    assert_eq!(
        dest.param_sets[0],
        ParamSet {
            locked: false,
            pos: [30.0, 10.0],
            rot: 1,
            class: "Power".into()
        }
    );
    assert_eq!(dest.diff_marks[0].pos, [40.0, 10.0]);
}

#[test]
fn moving_a_stem_onto_a_wire_reattaches_it_and_a_drop_off_the_wires_does_not() {
    let mut s = wire_sheet();
    s.param_sets.push(ParamSet {
        locked: false,
        pos: [20.0, 20.0],
        rot: 0,
        class: "P".into(),
    });
    // Dropped 1 unit from the wire: the stem snaps onto it.
    selection::move_group(&mut s, &[Sel::ParamSet(0)], vec2(0.0, -9.0));
    assert_eq!(s.param_sets[0].pos, [20.0, 10.0]);
    // Dropped 6 units from the wire: it stays where it was dropped.
    selection::move_group(&mut s, &[Sel::ParamSet(0)], vec2(0.0, 6.0));
    assert_eq!(s.param_sets[0].pos, [20.0, 16.0]);
}
