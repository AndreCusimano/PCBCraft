//! Space and X / Y on the schematic: every object kind turns on Space (a still selection), a drag of a set turns and
//! mirrors about the grab point (the anchor under the press), a drag measures from that anchor so it lands on the grid,
//! and a paste holds the anchor of the first copied object at the pointer.

use super::geom::snap_to;
use super::selection::{self, paste_reference};
use super::{Drag, Sel, SheetState};
use crate::model::*;
use eframe::egui::{pos2, vec2, Pos2, Vec2};

/// A sheet with a 10-unit grid and the built-in symbols, so parts and power ports have their definitions.
fn grid_sheet() -> Sheet {
    let mut s = Sheet {
        grid: 10.0,
        ..Sheet::default()
    };
    s.ensure_defs();
    s
}

/// Space on the still selection `sel` of `s`: the sheet changed.
fn space(s: &mut Sheet, sel: Sel) -> bool {
    let mut st = SheetState::new();
    st.sel = sel;
    super::edit::rotate_selected(s, &mut st)
}

fn label(x: f32, y: f32) -> NetLabel {
    NetLabel {
        pos: [x, y],
        text: "N1".into(),
        style: None,
        rot: 0,
        locked: false,
    }
}

fn port(x: f32, y: f32) -> Port {
    Port {
        locked: false,
        pos: [x, y],
        name: "IN".into(),
        io: PortIo::Input,
        rot: 0,
        width: 40.0,
        style: None,
    }
}

fn off_sheet(x: f32, y: f32) -> OffSheet {
    OffSheet {
        locked: false,
        pos: [x, y],
        name: "SIG".into(),
        rot: 0,
        style: None,
    }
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

fn bus(points: Vec<[f32; 2]>) -> Bus {
    Bus {
        color: None,
        locked: false,
        width: Default::default(),
        points,
    }
}

fn sheet_symbol(x: f32, y: f32, entries: Vec<SheetEntry>) -> SheetSymbol {
    SheetSymbol {
        locked: false,
        pos: [x, y],
        size: [60.0, 40.0],
        designator: "U1".into(),
        child: "Power.SchDoc".into(),
        entries,
        colours: Default::default(),
        link: Default::default(),
    }
}

fn entry(name: &str, side: EntrySide, offset: f32) -> SheetEntry {
    SheetEntry {
        name: name.into(),
        side,
        offset,
        io: PortIo::Input,
        len: None,
    }
}

fn text(x: f32, y: f32) -> SchText {
    SchText {
        locked: false,
        pos: [x, y],
        text: "Hello".into(),
        size: 8.0,
        rot: 0,
        style: None,
    }
}

fn note(min: [f32; 2], max: [f32; 2]) -> SchNote {
    SchNote {
        locked: false,
        collapsed: false,
        fill: None,
        border: None,
        min,
        max,
        text: "Check".into(),
        style: None,
    }
}

fn dims(min: [f32; 2], max: [f32; 2]) -> [f32; 2] {
    [max[0] - min[0], max[1] - min[1]]
}

// ---------------------------------------------------------------- Space on a still selection, per kind

#[test]
fn space_turns_a_part() {
    let mut s = grid_sheet();
    s.parts.push(Part {
        symbol: "Resistor".into(),
        pos: [100.0, 100.0],
        designator: "R1".into(),
        ..Default::default()
    });
    assert!(space(&mut s, Sel::Part(0)));
    assert_eq!((s.parts[0].rot, s.parts[0].pos), (3, [100.0, 100.0]), "a quarter turn about its anchor");
}

#[test]
fn space_turns_a_wire_about_its_centre() {
    let mut s = grid_sheet();
    s.wires.push(wire(vec![[0.0, 0.0], [40.0, 0.0]]));
    assert!(space(&mut s, Sel::Wire(0)));
    assert_eq!(s.wires[0].points, vec![[20.0, 20.0], [20.0, -20.0]]);
}

#[test]
fn space_turns_a_bus_about_its_centre() {
    let mut s = grid_sheet();
    s.buses.push(bus(vec![[0.0, 0.0], [40.0, 0.0]]));
    assert!(space(&mut s, Sel::Bus(0)));
    assert_eq!(s.buses[0].points, vec![[20.0, 20.0], [20.0, -20.0]]);
}

#[test]
fn space_turns_a_bus_entry() {
    let mut s = grid_sheet();
    s.bus_entries.push(BusEntry {
        locked: false,
        a: [40.0, 80.0],
        b: [50.0, 90.0],
    });
    let before = (s.bus_entries[0].a, s.bus_entries[0].b);
    assert!(space(&mut s, Sel::BusEntry(0)));
    assert_ne!((s.bus_entries[0].a, s.bus_entries[0].b), before, "the diagonal of the entry turns");
}

#[test]
fn space_turns_a_net_label_about_its_connection_point() {
    let mut s = grid_sheet();
    s.labels.push(label(30.0, 40.0));
    assert!(space(&mut s, Sel::Label(0)));
    assert_eq!((s.labels[0].rot, s.labels[0].pos), (3, [30.0, 40.0]));
}

#[test]
fn space_turns_a_port_about_its_connection_point() {
    let mut s = grid_sheet();
    s.ports.push(port(50.0, 10.0));
    assert!(space(&mut s, Sel::Port(0)));
    assert_eq!((s.ports[0].rot, s.ports[0].pos), (3, [50.0, 10.0]));
}

#[test]
fn space_turns_an_off_sheet_connector() {
    let mut s = grid_sheet();
    s.off_sheets.push(off_sheet(10.0, 40.0));
    assert!(space(&mut s, Sel::OffSheet(0)));
    assert_eq!((s.off_sheets[0].rot, s.off_sheets[0].pos), (3, [10.0, 40.0]));
}

#[test]
fn space_turns_a_power_port() {
    let mut s = grid_sheet();
    s.parts.push(Part {
        symbol: "Power Port".into(),
        pos: [100.0, 100.0],
        designator: String::new(),
        ..Default::default()
    });
    assert!(space(&mut s, Sel::Part(0)));
    assert_eq!(s.parts[0].rot, 3);
}

#[test]
fn space_turns_a_sheet_symbol_and_its_box() {
    let mut s = grid_sheet();
    s.sheet_symbols.push(sheet_symbol(150.0, 20.0, vec![entry("VIN", EntrySide::Left, 10.0)]));
    assert!(space(&mut s, Sel::SheetSymbol(0)));
    assert_eq!(s.sheet_symbols[0].size, [40.0, 60.0], "the box turns with its size swapped");
}

#[test]
fn space_turns_a_sheet_entry_to_the_next_edge() {
    let mut s = grid_sheet();
    s.sheet_symbols.push(sheet_symbol(150.0, 20.0, vec![entry("VIN", EntrySide::Left, 10.0)]));
    assert!(space(&mut s, Sel::SheetEntry(0, 0)));
    // Counter-clockwise on screen: the left edge goes to the bottom edge, the block keeps its size.
    assert_eq!(s.sheet_symbols[0].entries[0].side, EntrySide::Bottom);
    assert_eq!(s.sheet_symbols[0].size, [60.0, 40.0]);
}

#[test]
fn space_on_a_junction_keeps_it_on_its_point() {
    let mut s = grid_sheet();
    s.junctions.push(Junction::at([20.0, 30.0]));
    assert!(space(&mut s, Sel::Junction(0)), "a junction has no sense of turn, but Space is taken");
    assert_eq!(s.junctions[0].pos, [20.0, 30.0]);
}

#[test]
fn space_on_a_no_erc_keeps_it_on_its_point() {
    let mut s = grid_sheet();
    s.no_ercs.push(NoErc {
        color: None,
        locked: false,
        suppress: vec![],
        pos: [30.0, 10.0],
    });
    assert!(space(&mut s, Sel::NoErc(0)));
    assert_eq!(s.no_ercs[0].pos, [30.0, 10.0]);
}

#[test]
fn space_turns_a_parameter_set_about_its_stem() {
    let mut s = grid_sheet();
    s.param_sets.push(ParamSet {
        locked: false,
        pos: [20.0, 10.0],
        rot: 0,
        class: "Power".into(),
    });
    assert!(space(&mut s, Sel::ParamSet(0)));
    assert_eq!((s.param_sets[0].rot, s.param_sets[0].pos), (3, [20.0, 10.0]));
}

#[test]
fn space_turns_a_diff_pair_directive_about_its_stem() {
    let mut s = grid_sheet();
    s.diff_marks.push(DiffPairMark {
        locked: false,
        pos: [20.0, 30.0],
        rot: 0,
    });
    assert!(space(&mut s, Sel::DiffPairMark(0)));
    assert_eq!((s.diff_marks[0].rot, s.diff_marks[0].pos), (3, [20.0, 30.0]));
}

#[test]
fn space_turns_a_text() {
    let mut s = grid_sheet();
    s.texts.push(text(60.0, 40.0));
    assert!(space(&mut s, Sel::Text(0)));
    assert_eq!((s.texts[0].rot, s.texts[0].pos), (3, [60.0, 40.0]));
}

#[test]
fn space_turns_a_note_box() {
    let mut s = grid_sheet();
    s.notes.push(note([150.0, 100.0], [200.0, 130.0]));
    assert!(space(&mut s, Sel::Note(0)));
    let n = &s.notes[0];
    assert_eq!(dims(n.min, n.max), [30.0, 50.0], "the box turns: width and height swap");
}

#[test]
fn space_turns_a_line_drawing() {
    let mut s = grid_sheet();
    s.drawings.push(SchDrawing::Line {
        points: vec![[0.0, 0.0], [40.0, 0.0]],
        width: 1.0,
        color: None,
        ext: Default::default(),
    });
    assert!(space(&mut s, Sel::Drawing(0)));
    let SchDrawing::Line { points, .. } = &s.drawings[0] else {
        panic!("still a line")
    };
    assert_eq!(points, &vec![[20.0, 20.0], [20.0, -20.0]]);
}

#[test]
fn space_turns_a_rectangle_drawing() {
    let mut s = grid_sheet();
    s.drawings.push(SchDrawing::Rect {
        min: [0.0, 0.0],
        max: [40.0, 20.0],
        filled: false,
        width: 1.0,
        color: None,
        ext: Default::default(),
    });
    assert!(space(&mut s, Sel::Drawing(0)));
    let SchDrawing::Rect { min, max, .. } = &s.drawings[0] else {
        panic!("still a rectangle")
    };
    assert_eq!(dims(*min, *max), [20.0, 40.0]);
}

#[test]
fn space_turns_a_picture() {
    let mut s = grid_sheet();
    s.drawings.push(SchDrawing::Image {
        min: [0.0, 0.0],
        max: [40.0, 20.0],
        rot: 0,
        keep_aspect: true,
        px: [4, 2],
        name: String::new(),
        data: String::new(),
        border: false,
        ext: Default::default(),
    });
    assert!(space(&mut s, Sel::Drawing(0)));
    let SchDrawing::Image { min, max, rot, .. } = &s.drawings[0] else {
        panic!("still a picture")
    };
    assert_eq!(dims(*min, *max), [20.0, 40.0], "a picture turns with its box");
    assert_eq!(*rot, 3, "and its image turns too");
}

// ---------------------------------------------------------------- a group turns about its grid-snapped centre

#[test]
fn space_on_a_group_turns_it_about_the_snapped_centre_of_its_bounds() {
    let mut s = grid_sheet();
    s.junctions.push(Junction::at([13.0, 0.0]));
    s.junctions.push(Junction::at([33.0, 0.0]));
    let mut st = SheetState::new();
    st.multi = vec![Sel::Junction(0), Sel::Junction(1)];
    st.sel = Sel::Junction(0);
    assert!(super::edit::rotate_selected(&mut s, &mut st));
    // The bounds' centre (23, 0) snaps to (20, 0); the points go round it.
    assert_eq!(s.junctions[0].pos, [20.0, 7.0]);
    assert_eq!(s.junctions[1].pos, [20.0, -13.0]);
}

// ---------------------------------------------------------------- the grab point and the drag

#[test]
fn a_drag_measures_from_the_anchor_of_the_object_under_the_press() {
    let mut s = grid_sheet();
    s.labels.push(label(13.0, 7.0));
    s.parts.push(Part {
        symbol: "Resistor".into(),
        pos: [40.0, 40.0],
        ..Default::default()
    });
    let movable = [Sel::Label(0), Sel::Part(0)];
    // The label's anchor is its point (13, 7), not the corner of the selection's box.
    assert_eq!(super::drag_reference(&s, Sel::Label(0), &movable), Some(pos2(13.0, 7.0)));
    assert_ne!(
        Some(pos2(13.0, 7.0)),
        selection::selection_bbox(&s, &movable).map(|r| r.min),
        "the box corner is elsewhere"
    );
}

#[test]
fn a_drag_lands_the_anchor_under_the_press_on_the_grid() {
    let s = Sheet {
        grid: 10.0,
        ..Sheet::default()
    };
    let movable = [Sel::Junction(0)];
    let mut s = s;
    s.junctions.push(Junction::at([13.0, 7.0]));
    let a = super::drag_reference(&s, Sel::Junction(0), &movable).unwrap();
    // The press is 1 unit from the anchor; the pointer moves on; the anchor goes to the grid point under the pointer.
    let grab: Vec2 = vec2(1.0, 1.0);
    let mw = pos2(20.0, 12.0);
    let np = snap_to(mw - grab, 10.0, Pos2::ZERO);
    assert_eq!(np, pos2(20.0, 10.0));
    assert_eq!(np - a, vec2(7.0, 3.0), "the whole selection moves by this delta");
}

#[test]
fn a_drag_reference_falls_back_to_the_corner_of_the_bounds() {
    let mut s = grid_sheet();
    s.wires.push(wire(vec![[10.0, 10.0], [50.0, 10.0]]));
    s.junctions.push(Junction::at([30.0, 40.0]));
    let movable = [Sel::Wire(0), Sel::Junction(0)];
    // A wire has no anchor: the reference is the top-left corner of the selection's bounds.
    assert_eq!(super::drag_reference(&s, Sel::Wire(0), &movable), Some(pos2(10.0, 10.0)));
    // A press on a locked (not movable) object measures from the bounds too.
    assert_eq!(super::drag_reference(&s, Sel::Junction(0), &[Sel::Wire(0)]), Some(pos2(10.0, 10.0)));
}

fn drag_of(s: &Sheet, set: Vec<Sel>, origin: Pos2) -> Drag {
    Drag {
        grab: Vec2::ZERO,
        before: Some(s.clone()),
        start: s.clone(),
        set,
        origin,
        last: None,
    }
}

#[test]
fn space_during_a_drag_turns_the_set_about_the_grab_point_and_the_drag_goes_on() {
    let mut s = grid_sheet();
    s.junctions.push(Junction::at([0.0, 0.0]));
    s.junctions.push(Junction::at([50.0, 0.0]));
    let mut d = drag_of(&s, vec![Sel::Junction(0), Sel::Junction(1)], pos2(0.0, 0.0));
    let (mut undo, mut redo) = (vec![], vec![]);
    // Move a little first, then turn: the grab point (0, 0) stays where it is, the other point goes round it.
    assert!(super::wire_edit::drag_step(&mut s, &mut d, vec2(10.0, 0.0), false, &mut undo, &mut redo));
    assert!(super::wire_edit::drag_turn(&mut s, &mut d, &mut undo, &mut redo));
    assert_eq!(s.junctions[0].pos, [10.0, 0.0], "the anchor keeps the move so far");
    assert_eq!(
        s.junctions[1].pos,
        [10.0, -50.0],
        "the other point turned counter-clockwise about the grab point"
    );
    assert_eq!(undo.len(), 1, "one undo step for the whole drag");
    // The drag goes on from the turned start: the anchor follows the pointer, the turn stays.
    assert!(super::wire_edit::drag_step(&mut s, &mut d, vec2(20.0, 5.0), false, &mut undo, &mut redo));
    assert_eq!(s.junctions[0].pos, [20.0, 5.0]);
    assert_eq!(s.junctions[1].pos, [20.0, -45.0]);
    assert_eq!(undo.len(), 1, "still one undo step");
}

#[test]
fn x_and_y_during_a_drag_mirror_the_set_about_the_grab_point() {
    let mut s = grid_sheet();
    s.junctions.push(Junction::at([0.0, 0.0]));
    s.junctions.push(Junction::at([50.0, 20.0]));
    let mut d = drag_of(&s, vec![Sel::Junction(0), Sel::Junction(1)], pos2(0.0, 0.0));
    let (mut undo, mut redo) = (vec![], vec![]);
    assert!(super::wire_edit::drag_mirror(&mut s, &mut d, &mut undo, &mut redo, MirrorAxis::X));
    assert_eq!(s.junctions[1].pos, [-50.0, 20.0]);
    assert!(super::wire_edit::drag_mirror(&mut s, &mut d, &mut undo, &mut redo, MirrorAxis::Y));
    assert_eq!(s.junctions[1].pos, [-50.0, -20.0]);
    assert_eq!(undo.len(), 1, "one undo step for the drag");
}

#[test]
fn space_during_a_drag_turns_a_directive_and_an_empty_set_does_not_turn() {
    let mut s = grid_sheet();
    s.param_sets.push(ParamSet {
        locked: false,
        pos: [20.0, 10.0],
        rot: 0,
        class: String::new(),
    });
    let mut d = drag_of(&s, vec![Sel::ParamSet(0)], pos2(20.0, 10.0));
    let (mut undo, mut redo) = (vec![], vec![]);
    assert!(super::wire_edit::drag_turn(&mut s, &mut d, &mut undo, &mut redo));
    assert_eq!(s.param_sets[0].rot, 3);
    let mut none = drag_of(&s, vec![], pos2(0.0, 0.0));
    assert!(!super::wire_edit::drag_turn(&mut s, &mut none, &mut undo, &mut redo));
}

// ---------------------------------------------------------------- paste holds the anchor at the pointer

#[test]
fn a_paste_puts_the_anchor_of_the_first_object_at_the_pointer_and_keeps_the_others_offsets() {
    let mut clip = grid_sheet();
    clip.parts.push(Part {
        symbol: "Resistor".into(),
        pos: [10.0, 10.0],
        designator: "R1".into(),
        ..Default::default()
    });
    clip.parts.push(Part {
        symbol: "Resistor".into(),
        pos: [40.0, 20.0],
        designator: "R2".into(),
        ..Default::default()
    });
    let mut dst = grid_sheet();
    let mut st = SheetState::new();
    assert!(selection::paste_selection_as(&mut dst, &mut st, &clip, Some(pos2(100.0, 100.0)), false));
    assert_eq!(dst.parts[0].pos, [100.0, 100.0]);
    assert_eq!(dst.parts[1].pos, [130.0, 110.0], "the second part keeps its offset");
}

#[test]
fn the_reference_of_a_paste_is_the_first_object_with_an_anchor() {
    let mut clip = grid_sheet();
    clip.wires.push(wire(vec![[0.0, 0.0], [20.0, 0.0]]));
    clip.junctions.push(Junction::at([60.0, 30.0]));
    // The wire has no anchor; the junction is the first object that has one.
    assert_eq!(paste_reference(&clip), Some(pos2(60.0, 30.0)));
    let mut only_wire = grid_sheet();
    only_wire.wires.push(wire(vec![[5.0, 5.0], [20.0, 5.0]]));
    assert_eq!(
        paste_reference(&only_wire),
        Some(pos2(5.0, 5.0)),
        "without an anchor, the top-left corner of the bounds"
    );
    assert_eq!(paste_reference(&Sheet::default()), None, "an empty clipboard has no reference");
}

#[test]
fn the_dashed_box_of_a_paste_wraps_the_pasted_objects() {
    let mut clip = grid_sheet();
    clip.parts.push(Part {
        symbol: "Resistor".into(),
        pos: [40.0, 40.0],
        designator: "R1".into(),
        ..Default::default()
    });
    clip.parts.push(Part {
        symbol: "Resistor".into(),
        pos: [10.0, 90.0],
        designator: "R2".into(),
        ..Default::default()
    });
    clip.wires.push(wire(vec![[0.0, 20.0], [80.0, 20.0]]));
    let reference = paste_reference(&clip).unwrap();
    let src = selection::selection_bbox(&clip, &selection::all_objects(&clip)).unwrap();
    assert_ne!(reference, src.min, "the reference is a part's anchor, not the corner of the bounds");
    let at = pos2(200.0, 300.0);
    let job = super::PasteJob {
        clip: clip.clone(),
        moved: false,
        others: vec![],
    };
    let ghost_sheet = super::paste_ghost(&job, at).unwrap();
    let ghost = selection::selection_bbox(&ghost_sheet, &selection::all_objects(&ghost_sheet)).unwrap();
    let mut dst = grid_sheet();
    let mut st = SheetState::new();
    assert!(selection::paste_selection_as(&mut dst, &mut st, &clip, Some(at), false));
    let placed = selection::selection_bbox(&dst, &selection::all_objects(&dst)).unwrap();
    assert!(
        (ghost.min - placed.min).length() < 1e-3 && (ghost.max - placed.max).length() < 1e-3,
        "{ghost:?} vs {placed:?}"
    );
}
