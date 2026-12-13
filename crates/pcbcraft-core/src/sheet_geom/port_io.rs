//! Where the arrow of a schematic port points. A port has two connection points (`obj_point::port_ends`): its own point
//! and the far end of its body. The connected end is the one that a wire, a component pin or a junction touches; when
//! both or neither end is touched, the first end (the anchor, `pos`) is the connected one. The arrow of the port's type
//! points from or to that end (`obj_point::port_outline_at`). The electrical type itself is set by the user in Properties.

use super::connect::on_wire;
use super::geom::{p2, pins_world};
use super::obj_point;
use crate::model::{Port, Sheet};

/// True when a wire, a component pin or a junction touches the sheet point `q`.
pub fn touched(sheet: &Sheet, q: [f32; 2]) -> bool {
    let q = p2(q);
    on_wire(sheet, q)
        || sheet.parts.iter().any(|part| pins_world(sheet, part).iter().any(|x| x.distance(q) < 0.5))
        || sheet.junctions.iter().any(|j| p2(j.pos).distance(q) < 0.5)
}

/// The connected-end rule on its own: the far end is the connected one only when it is touched and the anchor is not.
pub fn far_is_connected(near_touched: bool, far_touched: bool) -> bool {
    far_touched && !near_touched
}

/// True when the port is connected at its far end and not at its connection point: its arrow then points the other
/// way. A port connected at both ends (or at neither) keeps the connection point as its connected end.
pub fn connected_far(sheet: &Sheet, p: &Port) -> bool {
    let [near, far] = obj_point::port_ends(p);
    far_is_connected(touched(sheet, near), touched(sheet, far))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Junction, PortIo, Wire};
    use emath::Pos2;

    fn port(io: PortIo, rot: u8) -> Port {
        Port {
            locked: false,
            pos: [100.0, 100.0],
            name: "SIG".into(),
            io,
            rot,
            width: 40.0,
            style: None,
        }
    }

    /// A sheet with `p` and one wire that starts at `end` and runs away from the port.
    fn sheet_wired_at(p: Port, end: [f32; 2]) -> Sheet {
        let away = [end[0] + 50.0, end[1] + 50.0];
        let wire = Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: vec![end, away],
        };
        Sheet {
            ports: vec![p],
            wires: vec![wire],
            ..Sheet::default()
        }
    }

    fn has(outline: &[Pos2], q: [f32; 2]) -> bool {
        outline.iter().any(|x| x.distance(Pos2::new(q[0], q[1])) < 0.01)
    }

    /// The outline of the first port of `s`, drawn with its connected end as `connected_far` decides.
    fn outline_of(s: &Sheet) -> Vec<Pos2> {
        obj_point::port_outline_at(&s.ports[0], connected_far(s, &s.ports[0]))
    }

    #[test]
    fn the_connected_end_is_the_touched_one_and_the_anchor_wins_a_tie() {
        assert!(!far_is_connected(false, false), "neither: the anchor");
        assert!(!far_is_connected(true, false), "the anchor touched");
        assert!(far_is_connected(false, true), "only the far end touched");
        assert!(!far_is_connected(true, true), "both touched: the anchor");
    }

    #[test]
    fn a_wire_on_the_left_end_or_the_right_end_picks_that_end() {
        // Rot 0: the anchor is the left end (100, 100), the far end the right end (140, 100).
        let left = sheet_wired_at(port(PortIo::Input, 0), [100.0, 100.0]);
        assert!(!connected_far(&left, &left.ports[0]));
        let right = sheet_wired_at(port(PortIo::Input, 0), [140.0, 100.0]);
        assert!(connected_far(&right, &right.ports[0]));
    }

    #[test]
    fn a_rotated_port_picks_its_far_end_the_same_way() {
        // Rot 1: the body runs down, so the far end is at (100, 140).
        let p = port(PortIo::Input, 1);
        let [near, far] = obj_point::port_ends(&p);
        assert!(has(&[Pos2::new(far[0], far[1])], [100.0, 140.0]), "far end {far:?}");
        let s = sheet_wired_at(p.clone(), far);
        assert!(connected_far(&s, &s.ports[0]));
        let s = sheet_wired_at(p, near);
        assert!(!connected_far(&s, &s.ports[0]));
    }

    #[test]
    fn a_junction_on_an_end_counts_as_a_connection() {
        let junction = |pos| Junction {
            pos,
            auto: false,
            locked: false,
            size: Default::default(),
            color: None,
        };
        let s = Sheet {
            ports: vec![port(PortIo::Input, 0)],
            junctions: vec![junction([140.0, 100.0])],
            ..Sheet::default()
        };
        assert!(connected_far(&s, &s.ports[0]), "a junction on the far end");
        let s = Sheet {
            ports: vec![port(PortIo::Input, 0)],
            junctions: vec![junction([100.0, 100.0])],
            ..Sheet::default()
        };
        assert!(!connected_far(&s, &s.ports[0]), "a junction on the anchor");
    }

    #[test]
    fn each_type_draws_its_arrow_at_the_right_end_for_both_wire_ends_and_a_turned_port() {
        for rot in [0u8, 1] {
            for far_wired in [false, true] {
                for io in [PortIo::Unspecified, PortIo::Input, PortIo::Output, PortIo::Bidirectional] {
                    let p = port(io, rot);
                    let [near, far] = obj_point::port_ends(&p);
                    let (conn, other) = if far_wired { (far, near) } else { (near, far) };
                    let s = sheet_wired_at(p, conn);
                    let outline = outline_of(&s);
                    let (at_conn, at_other) = (has(&outline, conn), has(&outline, other));
                    let ctx = format!("io {io:?}, rot {rot}, wired at the far end {far_wired}");
                    match io {
                        PortIo::Unspecified => assert!(!at_conn && !at_other, "no arrow: {ctx}"),
                        PortIo::Input => assert!(at_conn && !at_other, "input points at the connected end: {ctx}"),
                        PortIo::Output => assert!(at_other && !at_conn, "output points away from it: {ctx}"),
                        PortIo::Bidirectional => assert!(at_conn && at_other, "arrows at both ends: {ctx}"),
                    }
                }
            }
        }
    }

    #[test]
    fn an_unconnected_port_keeps_its_own_orientation() {
        // Nothing touches it: the anchor is the connected end, so an input points at the anchor and an output away.
        let s = Sheet {
            ports: vec![port(PortIo::Input, 0)],
            ..Sheet::default()
        };
        assert!(has(&outline_of(&s), [100.0, 100.0]));
        let s = Sheet {
            ports: vec![port(PortIo::Output, 0)],
            ..Sheet::default()
        };
        let outline = outline_of(&s);
        assert!(has(&outline, [140.0, 100.0]) && !has(&outline, [100.0, 100.0]));
    }
}
