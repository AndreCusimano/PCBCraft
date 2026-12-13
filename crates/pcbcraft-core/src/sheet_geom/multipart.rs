//! Multi-part components on a schematic: a symbol whose alternative has two or more parts (a dual op-amp, A and B).
//! Placing one puts all of its parts on the sheet at once, side by side, as separate placed `Part`s: part k has
//! `part == k`, every part shares the designator (drawn "U1_A", "U1_B", ...), the value, the component and one
//! nonzero `group` id. The group is the component: annotation numbers it once, the netlist reads it as one
//! component with the pins of all its parts, and each part can be moved, cut or pasted on its own.
//! Parts placed before groups existed (`group == 0`) are not touched by any of this.

use super::geom::{local_bbox, p2, pins_world, rot_v, seg_dist};
use crate::model::symbol::part_letter;
use crate::model::{Part, Sheet, SymbolDef};
#[cfg(any(test, feature = "test-support"))]
use crate::model::{SymGraphic, SymStyle};
use emath::{vec2, Pos2};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Space between the boxes of two parts of one group, in sheet units.
pub const PART_GAP: f32 = 10.0;

pub static NEXT_GROUP: AtomicU64 = AtomicU64::new(1);

/// A new group id, unique within a run (a counter) and across runs (the clock in the high bits).
pub fn new_group_id() -> u64 {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let n = NEXT_GROUP.fetch_add(1, Ordering::Relaxed);
    (t.rotate_left(24) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15)).max(1)
}

/// Where each part of `def` goes when the group's top-left corner is at `at` and the group is turned by `rot`:
/// part 1 first. The parts sit side by side, left to right, `PART_GAP` apart, with their boxes' tops in one row.
/// `def` is the symbol's first alternative.
pub fn part_places(def: &SymbolDef, at: [f32; 2], rot: u8) -> Vec<[f32; 2]> {
    let mut x = 0.0;
    (1..=def.parts_count())
        .map(|k| {
            let b = local_bbox(&def.view(0, k));
            let local = vec2(x - b.min.x, -b.min.y);
            x += b.width() + PART_GAP;
            let w = rot_v(local, rot);
            [at[0] + w.x, at[1] + w.y]
        })
        .collect()
}

/// Places every part of the symbol `name` (its definition `def`) at `at`, as one group, and returns the indices
/// of the new parts in `sheet.parts`, part 1 first. The caller stores the definition in the sheet.
#[allow(clippy::too_many_arguments)]
pub fn place_group(
    sheet: &mut Sheet,
    name: &str,
    def: &SymbolDef,
    at: [f32; 2],
    rot: u8,
    designator: &str,
    value: &str,
    component: &str,
    params: &[(String, String)],
) -> Vec<usize> {
    let group = new_group_id();
    let first = sheet.parts.len();
    for (k, pos) in part_places(def, at, rot).into_iter().enumerate() {
        sheet.parts.push(Part {
            symbol: name.into(),
            pos,
            rot,
            designator: designator.into(),
            value: value.into(),
            component: component.into(),
            part: k as u8 + 1,
            group,
            params: params.to_vec(),
            ..Default::default()
        });
    }
    (first..sheet.parts.len()).collect()
}

/// The designator as the sheet draws it: a part of a group reads as its component's designator and its letter
/// ("U1_B"); every other part reads as its designator.
pub fn designator_label(part: &Part) -> String {
    if part.group != 0 && part.part > 0 {
        format!("{}_{}", part.designator, part_letter(part.part))
    } else {
        part.designator.clone()
    }
}

/// The indices of the parts of group `group` (empty for 0).
pub fn members(sheet: &Sheet, group: u64) -> Vec<usize> {
    if group == 0 {
        return vec![];
    }
    sheet.parts.iter().enumerate().filter(|(_, p)| p.group == group).map(|(i, _)| i).collect()
}

/// True when a wire, a net label, a port or an off-sheet connector touches one of the pins of part `i`.
pub fn is_connected(sheet: &Sheet, i: usize) -> bool {
    let Some(part) = sheet.parts.get(i) else { return false };
    let touches = |q: Pos2| {
        sheet.wires.iter().any(|w| match w.points.as_slice() {
            [only] => p2(*only).distance(q) < 0.5,
            pts => pts.windows(2).any(|s| seg_dist(q, p2(s[0]), p2(s[1])) < 0.5),
        }) || sheet.labels.iter().any(|l| p2(l.pos).distance(q) < 0.5)
            || sheet
                .ports
                .iter()
                .any(|p| super::obj_point::port_ends(p).iter().any(|&e| p2(e).distance(q) < 0.5))
            || sheet.off_sheets.iter().any(|o| p2(o.pos).distance(q) < 0.5)
    };
    pins_world(sheet, part).into_iter().any(touches)
}

/// Why the parts `sel` (indices into `sheet.parts`) cannot be deleted, if they cannot. A part of a multi-part
/// component that a wire is connected to stays until its pins are free; one that nothing is connected to goes on
/// its own. A connected part goes when its whole component is selected with it.
pub fn delete_refusal(sheet: &Sheet, sel: &[usize]) -> Option<String> {
    sel.iter().find_map(|&i| {
        let p = sheet.parts.get(i)?;
        if p.group == 0 || p.part == 0 || !is_connected(sheet, i) {
            return None;
        }
        let whole = members(sheet, p.group).iter().all(|m| sel.contains(m));
        (!whole).then(|| {
            format!(
                "{} is connected to the schematic: disconnect its pins before deleting it (a part with no connections can be deleted on its own)",
                designator_label(p)
            )
        })
    })
}

/// A two-part test component (a dual op-amp without power pins): part A has inputs 1, 2 and output 3, part B
/// has inputs 5, 6 and output 7. Only for the tests.
#[cfg(any(test, feature = "test-support"))]
pub fn test_dual_opamp() -> SymbolDef {
    use crate::model::{PinDef, PinType};
    let pin = |number: &str, ptype: PinType, pos: [f32; 2], dir: u8, part: u8| PinDef {
        number: number.into(),
        name: String::new(),
        ptype,
        pos,
        len: 10.0,
        dir,
        show_number: true,
        show_name: false,
        part,
    };
    let triangle = |cx: f32, part: u8| SymGraphic::Polygon {
        pts: vec![[cx - 10.0, -10.0], [cx - 10.0, 10.0], [cx + 10.0, 0.0]],
        filled: false,
        style: SymStyle { part, ..Default::default() },
    };
    SymbolDef {
        name: "Dual Op-Amp".into(),
        description: "Two op-amps in one package (screenshot and test component)".into(),
        prefix: "U".into(),
        default_value: "LM358".into(),
        power: None,
        parts: 2,
        bbox: [[-20.0, -15.0], [80.0, 15.0]],
        part_offsets: vec![],
        alt0_name: String::new(),
        alternates: vec![],
        line_color: None,
        show_name_off: false,
        icon: Default::default(),
        pins: vec![
            pin("1", crate::model::PinType::Input, [-20.0, -5.0], 0, 1),
            pin("2", crate::model::PinType::Input, [-20.0, 5.0], 0, 1),
            pin("3", crate::model::PinType::Output, [20.0, 0.0], 2, 1),
            pin("5", crate::model::PinType::Input, [40.0, -5.0], 0, 2),
            pin("6", crate::model::PinType::Input, [40.0, 5.0], 0, 2),
            pin("7", crate::model::PinType::Output, [80.0, 0.0], 2, 2),
        ],
        graphics: vec![triangle(0.0, 1), triangle(60.0, 2)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet_with_dual() -> Sheet {
        let mut s = Sheet::default();
        let def = test_dual_opamp();
        s.symbols.insert(def.name.clone(), def.clone());
        place_group(&mut s, &def.name, &def, [100.0, 100.0], 0, "U1", "LM358", "", &[]);
        s
    }

    #[test]
    fn placing_a_two_part_component_creates_two_parts_with_one_designator_and_suffixes() {
        let s = sheet_with_dual();
        assert_eq!(s.parts.len(), 2);
        assert_eq!(s.parts[0].part, 1);
        assert_eq!(s.parts[1].part, 2);
        assert!(s.parts.iter().all(|p| p.designator == "U1"));
        assert_eq!(designator_label(&s.parts[0]), "U1_A");
        assert_eq!(designator_label(&s.parts[1]), "U1_B");
        assert_ne!(s.parts[0].group, 0);
        assert_eq!(s.parts[0].group, s.parts[1].group);
    }

    #[test]
    fn parts_sit_side_by_side_left_to_right_with_a_gap() {
        let s = sheet_with_dual();
        let def = test_dual_opamp();
        let (a, b) = (local_bbox(&def.view(0, 1)), local_bbox(&def.view(0, 2)));
        // The boxes' left edges: part B's is one box width and one gap right of part A's.
        let left_a = s.parts[0].pos[0] + a.min.x;
        let left_b = s.parts[1].pos[0] + b.min.x;
        assert!(
            (left_b - left_a - (a.width() + PART_GAP)).abs() < 1e-3,
            "part B starts after part A's box and a gap"
        );
        assert_eq!(s.parts[0].pos[1], s.parts[1].pos[1], "the tops are in one row");
    }

    #[test]
    fn a_part_without_wires_is_not_connected_and_a_wired_one_is() {
        let mut s = sheet_with_dual();
        assert!(!is_connected(&s, 0) && !is_connected(&s, 1));
        // a wire ending on part A's pin 3 tip (local (20, 0) at the part's place)
        let tip = pins_world(&s, &s.parts[0])[2];
        s.wires.push(crate::model::Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: vec![[tip.x, tip.y], [tip.x + 30.0, tip.y]],
        });
        assert!(is_connected(&s, 0));
        assert!(!is_connected(&s, 1));
    }

    #[test]
    fn an_unconnected_part_deletes_alone_and_a_connected_one_is_refused() {
        let mut s = sheet_with_dual();
        assert!(delete_refusal(&s, &[1]).is_none(), "B has no wires: it goes on its own");
        let tip = pins_world(&s, &s.parts[0])[2];
        s.wires.push(crate::model::Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: vec![[tip.x, tip.y], [tip.x + 30.0, tip.y]],
        });
        let msg = delete_refusal(&s, &[0]).expect("A is connected");
        assert!(msg.contains("U1_A"), "{msg}");
        assert!(delete_refusal(&s, &[0, 1]).is_none(), "the whole component goes together");
    }

    #[test]
    fn a_group_id_is_never_zero_and_is_fresh_each_time() {
        let a = new_group_id();
        let b = new_group_id();
        assert!(a != 0 && b != 0 && a != b);
    }

    #[test]
    fn a_part_of_an_ungrouped_symbol_keeps_its_plain_designator() {
        let p = Part {
            designator: "R1".into(),
            part: 2,
            ..Default::default()
        };
        assert_eq!(designator_label(&p), "R1", "old multi-part placements (no group) are drawn as before");
    }
}
