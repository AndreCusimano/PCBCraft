//! Tab selection of connected schematic wires and graphic lines.
//!
//! With a wire selected, each Tab press grows the selection by one stage:
//! 1. the wires connected to it: the whole net's wires on this sheet, through corners, T joints and
//!    junctions (`highlight::wires_connected_to`), not through part pins;
//! 2. also the parts whose pins touch those wires, and the net labels, ports and off-sheet
//!    connectors that sit on them.
//!
//! With a graphic line selected, Tab selects the lines chained end to end; further presses add
//! nothing.
//!
//! `SheetState::tab_stage` counts the presses. A selection that is not the one the last press made
//! (a click, a rubber band) starts again at stage 1.

use super::geom::pins_world;
use super::highlight::{on_pts, wires_connected_to};
use super::{selection, Sel, SheetState, Tool};
use crate::model::{SchDrawing, Sheet};

/// Tab presses that grow the selection; later presses add nothing.
pub const MAX_STAGE: u8 = 2;

/// Two graphic line ends join when both coordinates differ by at most this (sheet units).
const JOIN: f32 = 0.01;

/// True when `s` is a wire of the sheet (the seed of both stages).
fn is_wire_seed(sheet: &Sheet, s: Sel) -> bool {
    matches!(s, Sel::Wire(i) if i < sheet.wires.len() && !sheet.wires[i].points.is_empty())
}

/// True when `s` is a graphic line (a polyline drawing).
fn is_line_seed(sheet: &Sheet, s: Sel) -> bool {
    matches!(s, Sel::Drawing(i) if matches!(sheet.drawings.get(i), Some(SchDrawing::Line { points, .. }) if points.len() >= 2))
}

/// The two end points of graphic line `i`, if it is a line.
fn line_ends(sheet: &Sheet, i: usize) -> Option<[[f32; 2]; 2]> {
    match sheet.drawings.get(i)? {
        SchDrawing::Line { points, .. } if points.len() >= 2 => Some([points[0], points[points.len() - 1]]),
        _ => None,
    }
}

fn near(p: [f32; 2], q: [f32; 2]) -> bool {
    (p[0] - q[0]).abs() <= JOIN && (p[1] - q[1]).abs() <= JOIN
}

/// The graphic lines chained to the seeds: every line reachable through shared ends. Seeds come first.
fn line_chain(sheet: &Sheet, seeds: &[usize]) -> Vec<usize> {
    let all: Vec<usize> = (0..sheet.drawings.len()).filter(|&i| line_ends(sheet, i).is_some()).collect();
    let mut order: Vec<usize> = seeds.iter().copied().filter(|i| all.contains(i)).collect();
    let mut k = 0;
    while k < order.len() {
        let [a, b] = line_ends(sheet, order[k]).unwrap_or_default();
        k += 1;
        for &j in &all {
            if order.contains(&j) {
                continue;
            }
            let [c, d] = line_ends(sheet, j).unwrap_or_default();
            if [a, b].iter().any(|p| [c, d].iter().any(|q| near(*p, *q))) {
                order.push(j);
            }
        }
    }
    order
}

/// The selection after `stage` Tab presses from the selection `sels`. Stage 0 returns `sels`.
/// Everything in `sels` stays selected; the result lists it first, then what the stage adds.
pub fn grow(sheet: &Sheet, sels: &[Sel], stage: u8) -> Vec<Sel> {
    let mut out: Vec<Sel> = sels.to_vec();
    if stage == 0 {
        return out;
    }
    let stage = stage.min(MAX_STAGE);
    let wires: Vec<usize> = sels
        .iter()
        .filter_map(|s| {
            if is_wire_seed(sheet, *s) {
                if let Sel::Wire(i) = s {
                    Some(*i)
                } else {
                    None
                }
            } else {
                None
            }
        })
        .collect();
    let lines: Vec<usize> = sels
        .iter()
        .filter_map(|s| {
            if is_line_seed(sheet, *s) {
                if let Sel::Drawing(i) = s {
                    Some(*i)
                } else {
                    None
                }
            } else {
                None
            }
        })
        .collect();
    let mut found: Vec<Sel> = vec![];
    if !wires.is_empty() {
        // Every wire joined to a seed: the wires through its first point, and on from them.
        let mut net: Vec<usize> = vec![];
        for &w in &wires {
            for j in wires_connected_to(sheet, sheet.wires[w].points[0]) {
                if !net.contains(&j) {
                    net.push(j);
                }
            }
        }
        found.extend(net.iter().copied().map(Sel::Wire));
        if stage >= 2 {
            let touch = |p: [f32; 2]| net.iter().any(|&i| on_pts(&sheet.wires[i].points, p));
            for (pi, part) in sheet.parts.iter().enumerate() {
                if pins_world(sheet, part).iter().any(|q| touch([q.x, q.y])) {
                    found.push(Sel::Part(pi));
                }
            }
            found.extend((0..sheet.labels.len()).filter(|&i| touch(sheet.labels[i].pos)).map(Sel::Label));
            found.extend((0..sheet.ports.len()).filter(|&i| touch(sheet.ports[i].pos)).map(Sel::Port));
            found.extend((0..sheet.off_sheets.len()).filter(|&i| touch(sheet.off_sheets[i].pos)).map(Sel::OffSheet));
        }
    }
    if !lines.is_empty() {
        found.extend(line_chain(sheet, &lines).into_iter().map(Sel::Drawing));
    }
    for s in found {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// The selection as a set: the same objects in another order count as equal.
fn same_set(a: &[Sel], b: &[Sel]) -> bool {
    a.len() == b.len() && a.iter().all(|s| b.contains(s))
}

/// True when a Tab press should grow the selection: the Select tool, not pasting, and a wire or a
/// graphic line selected.
pub fn applies(st: &SheetState, sheet: &Sheet) -> bool {
    st.tool == Tool::Select && st.paste.is_none() && selection::current(st).iter().any(|s| is_wire_seed(sheet, *s) || is_line_seed(sheet, *s))
}

/// One Tab press on the schematic: grows the selection by the next stage. Returns true when the
/// selection changed.
pub fn press(sheet: &Sheet, st: &mut SheetState) -> bool {
    // With one segment of a drawn line or polygon picked, the first press takes the whole of it (then its chain).
    let whole = matches!(st.sel, Sel::Drawing(_)) && st.wire_seg.take().is_some();
    if !applies(st, sheet) {
        return whole;
    }
    let before = selection::current(st);
    // A selection the last press did not make starts again from the first stage.
    let done = if same_set(&before, &st.tab_list) { st.tab_stage } else { 0 };
    if done >= MAX_STAGE {
        return false;
    }
    let stage = done + 1;
    let list = super::selection::keep_shown(sheet, &super::obj_kind::pick_mask(&st.filter, &st.vis), grow(sheet, &before, stage));
    let changed = whole || !same_set(&list, &before);
    let primary = if list.contains(&st.sel) {
        st.sel
    } else {
        list.last().copied().unwrap_or(Sel::None)
    };
    selection::store(st, list.clone(), primary);
    st.tab_stage = stage;
    st.tab_list = list;
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{builtin_symbols, Junction, NetLabel, Part, Wire};

    fn wire(points: &[[f32; 2]]) -> Wire {
        Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: points.to_vec(),
        }
    }

    fn line(points: &[[f32; 2]]) -> SchDrawing {
        SchDrawing::Line {
            color: None,
            ext: Default::default(),
            points: points.to_vec(),
            width: 1.0,
        }
    }

    /// Places a resistor on `sheet` so that its first pin lies at `at`.
    fn resistor_pin_at(sheet: &mut Sheet, at: [f32; 2]) {
        let def = builtin_symbols().into_iter().find(|d| d.name == "Resistor").expect("a resistor symbol");
        sheet.symbols.insert(def.name.clone(), def);
        let mut p = Part {
            symbol: "Resistor".into(),
            ..Part::default()
        };
        let off = pins_world(sheet, &p)[0];
        p.pos = [at[0] - (off.x - p.pos[0]), at[1] - (off.y - p.pos[1])];
        sheet.parts.push(p);
    }

    #[test]
    fn stage_one_follows_the_wires_through_t_joints_and_junctions() {
        let mut s = Sheet::default();
        s.wires.push(wire(&[[0.0, 0.0], [10.0, 0.0]]));
        s.wires.push(wire(&[[5.0, 0.0], [5.0, 10.0]])); // T on wire 0
        s.wires.push(wire(&[[20.0, 0.0], [30.0, 0.0]])); // another net
        let out = grow(&s, &[Sel::Wire(0)], 1);
        assert!(out.contains(&Sel::Wire(0)) && out.contains(&Sel::Wire(1)));
        assert!(!out.contains(&Sel::Wire(2)));
        // A wire that only crosses, without a junction, is another net.
        let mut c = Sheet::default();
        c.wires.push(wire(&[[0.0, 0.0], [10.0, 0.0]]));
        c.wires.push(wire(&[[5.0, -5.0], [5.0, 5.0]]));
        assert!(!grow(&c, &[Sel::Wire(0)], 1).contains(&Sel::Wire(1)));
        c.junctions.push(Junction::at([5.0, 0.0]));
        assert!(grow(&c, &[Sel::Wire(0)], 1).contains(&Sel::Wire(1)), "a junction joins the crossing");
    }

    #[test]
    fn stage_one_does_not_go_through_part_pins() {
        let mut s = Sheet::default();
        s.wires.push(wire(&[[0.0, 0.0], [10.0, 0.0]]));
        s.wires.push(wire(&[[10.0, 0.0], [20.0, 0.0]]));
        resistor_pin_at(&mut s, [10.0, 0.0]);
        // The part sits on the joint: its pins touch both wires, but stage 1 keeps to the wires.
        let out = grow(&s, &[Sel::Wire(0)], 1);
        assert!(!out.iter().any(|x| matches!(x, Sel::Part(_))));
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn stage_two_adds_the_parts_and_the_labels_on_the_net() {
        let mut s = Sheet::default();
        s.wires.push(wire(&[[0.0, 0.0], [10.0, 0.0]]));
        s.wires.push(wire(&[[10.0, 0.0], [10.0, 8.0]]));
        s.wires.push(wire(&[[40.0, 0.0], [50.0, 0.0]]));
        resistor_pin_at(&mut s, [10.0, 8.0]);
        resistor_pin_at(&mut s, [60.0, 60.0]);
        s.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [0.0, 0.0],
            text: "VCC".into(),
            style: None,
        });
        s.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [45.0, 0.0],
            text: "OTHER".into(),
            style: None,
        });
        let s1 = grow(&s, &[Sel::Wire(0)], 1);
        assert!(!s1.iter().any(|x| matches!(x, Sel::Part(_) | Sel::Label(_))));
        let s2 = grow(&s, &[Sel::Wire(0)], 2);
        assert!(s2.contains(&Sel::Part(0)), "the part whose pin touches the net joins");
        assert!(!s2.contains(&Sel::Part(1)), "a part away from the net stays out");
        assert!(s2.contains(&Sel::Label(0)) && !s2.contains(&Sel::Label(1)));
        assert!(!s2.contains(&Sel::Wire(2)));
        // Stages stop at the second; a third press adds nothing.
        assert_eq!(grow(&s, &s2, 2), s2);
    }

    #[test]
    fn graphic_lines_chain_end_to_end_only() {
        let mut s = Sheet::default();
        s.drawings.push(line(&[[0.0, 0.0], [5.0, 0.0]]));
        s.drawings.push(line(&[[5.0, 0.0], [5.0, 5.0]]));
        s.drawings.push(line(&[[5.0, 5.0], [9.0, 9.0], [12.0, 9.0]]));
        s.drawings.push(line(&[[30.0, 30.0], [40.0, 30.0]]));
        s.wires.push(wire(&[[0.0, 0.0], [5.0, 0.0]]));
        let out = grow(&s, &[Sel::Drawing(0)], 1);
        assert!(out.contains(&Sel::Drawing(1)) && out.contains(&Sel::Drawing(2)));
        assert!(!out.contains(&Sel::Drawing(3)), "a far line is not chained");
        assert!(!out.contains(&Sel::Wire(0)), "lines do not pull in wires");
        assert_eq!(grow(&s, &out, 2), out, "lines have no second stage");
    }

    #[test]
    fn tab_presses_step_through_the_stages_and_a_new_selection_starts_again() {
        let mut s = Sheet::default();
        s.wires.push(wire(&[[0.0, 0.0], [10.0, 0.0]]));
        s.wires.push(wire(&[[10.0, 0.0], [10.0, 8.0]]));
        resistor_pin_at(&mut s, [10.0, 8.0]);
        let mut st = SheetState::new();
        st.sel = Sel::Wire(0);
        assert!(press(&s, &mut st));
        assert_eq!(st.tab_stage, 1);
        assert!(selection::current(&st).contains(&Sel::Wire(1)));
        assert!(press(&s, &mut st));
        assert!(selection::current(&st).contains(&Sel::Part(0)));
        assert!(!press(&s, &mut st), "the third press changes nothing");
        // A click on another wire starts again at stage 1.
        st.sel = Sel::Wire(1);
        st.multi.clear();
        assert!(press(&s, &mut st));
        assert_eq!(st.tab_stage, 1);
        // Tab does nothing with a part selected.
        st.sel = Sel::Part(0);
        st.multi.clear();
        assert!(!applies(&st, &s));
        assert!(!press(&s, &mut st));
    }
}
