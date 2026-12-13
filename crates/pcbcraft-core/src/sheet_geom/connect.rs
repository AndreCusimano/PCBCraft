//! Connection points: wire hotspots, junctions and connectivity helpers.

use super::geom::{p2, pins_world, seg_dist};
use crate::model::*;
use emath::Pos2;

/// Electrical points that are not wire ends or pins: ports, off-sheet connectors, bus entry ends
/// and sheet entries. A wire or a pin on one of them is connected.
pub fn object_point(sheet: &Sheet, p: Pos2) -> bool {
    let near = |q: [f32; 2]| p2(q).distance(p) < 0.5;
    sheet.ports.iter().any(|x| super::obj_point::port_ends(x).iter().any(|&q| near(q)))
        || sheet.off_sheets.iter().any(|x| near(x.pos))
        || sheet.bus_entries.iter().any(|e| near(e.a) || near(e.b))
        || sheet.sheet_symbols.iter().any(|s| s.entries.iter().any(|e| p2(e.point(s)).distance(p) < 0.5))
}

/// True when a No-ERC marker sits on `p`.
pub fn no_erc_at(sheet: &Sheet, p: Pos2) -> bool {
    sheet.no_ercs.iter().any(|n| p2(n.pos).distance(p) < 0.5)
}

/// Snaps to a nearby pin, wire corner or electrical object when hotspot snapping is on.
pub fn hotspot(sheet: &Sheet, w: Pos2, reach: f32) -> Option<Pos2> {
    let mut best: Option<(f32, Pos2)> = None;
    let mut consider = |p: Pos2| {
        let d = p.distance(w);
        if d <= reach && best.is_none_or(|b| d < b.0) {
            best = Some((d, p));
        }
    };
    for part in &sheet.parts {
        for pin in pins_world(sheet, part) {
            consider(pin);
        }
    }
    for wire in &sheet.wires {
        for q in &wire.points {
            consider(p2(*q));
        }
    }
    for x in &sheet.ports {
        for q in super::obj_point::port_ends(x) {
            consider(p2(q));
        }
    }
    for x in &sheet.off_sheets {
        consider(p2(x.pos));
    }
    for e in &sheet.bus_entries {
        consider(p2(e.a));
        consider(p2(e.b));
    }
    for s in &sheet.sheet_symbols {
        for e in &s.entries {
            consider(p2(e.point(s)));
        }
    }
    best.map(|b| b.1)
}

pub fn on_wire(sheet: &Sheet, p: Pos2) -> bool {
    sheet.wires.iter().any(|w| w.points.windows(2).any(|s| seg_dist(p, p2(s[0]), p2(s[1])) < 0.5))
}

/// True when a wire end placed at `p` is connected to something.
pub fn is_connection_point(sheet: &Sheet, p: Pos2) -> bool {
    sheet.parts.iter().any(|part| pins_world(sheet, part).iter().any(|q| q.distance(p) < 0.5)) || on_wire(sheet, p) || object_point(sheet, p)
}

/// Where a junction dot belongs (the rule of the editor, see `refresh_auto_junctions`): at a wire
/// end that lies inside another wire (a T), and at a point where three or more wire ends and pins
/// meet. Two ends that only touch are a plain connection, and wires that cross are not connected.
pub fn junction_spots(sheet: &Sheet) -> Vec<Pos2> {
    let ends: Vec<Pos2> = sheet
        .wires
        .iter()
        .filter(|w| w.points.len() >= 2)
        .flat_map(|w| [p2(w.points[0]), p2(w.points[w.points.len() - 1])])
        .collect();
    let pins: Vec<Pos2> = sheet.parts.iter().flat_map(|part| pins_world(sheet, part)).collect();
    let mut out: Vec<Pos2> = vec![];
    for (i, &e) in ends.iter().enumerate() {
        let at_e = ends.iter().enumerate().filter(|(j, q)| *j != i && q.distance(e) < 0.5).count() + 1;
        let on_pins = pins.iter().filter(|q| q.distance(e) < 0.5).count();
        let through = sheet.wires.iter().filter(|o| inside_wire(o, e)).count();
        let t_joint = through >= 1;
        if (t_joint || at_e + on_pins >= 3) && !out.iter().any(|q| q.distance(e) < 0.5) {
            out.push(e);
        }
    }
    out
}

/// The junction dots the editor shows: `junction_spots`.
pub fn junctions(sheet: &Sheet) -> Vec<Pos2> {
    junction_spots(sheet)
}

/// True when `p` lies strictly inside a segment of the wire `o` (not at one of its corners).
pub fn inside_wire(o: &Wire, p: Pos2) -> bool {
    o.points.windows(2).any(|s| {
        let (a, b) = (p2(s[0]), p2(s[1]));
        seg_dist(p, a, b) < 0.5 && p.distance(a) > 0.5 && p.distance(b) > 0.5
    })
}

/// Brings the automatic dots in line with the wires: adds a dot where `junction_spots` finds one and
/// removes automatic dots that no longer have a reason. Dots the person placed are never touched.
/// Returns how many dots were added or removed.
pub fn refresh_auto_junctions(sheet: &mut Sheet) -> usize {
    let spots = junction_spots(sheet);
    let near = |a: [f32; 2], p: Pos2| p2(a).distance(p) < 0.5;
    let before = sheet.junctions.len();
    sheet.junctions.retain(|j| !j.auto || spots.iter().any(|s| near(j.pos, *s)));
    let mut changed = before - sheet.junctions.len();
    for p in spots {
        if !sheet.junctions.iter().any(|j| near(j.pos, p)) {
            sheet.junctions.push(Junction {
                color: None,
                locked: false,
                size: Default::default(),
                pos: [p.x, p.y],
                auto: true,
            });
            changed += 1;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use emath::pos2;

    fn wire(pts: &[(f32, f32)]) -> Wire {
        Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: pts.iter().map(|&(x, y)| [x, y]).collect(),
        }
    }

    #[test]
    fn t_join_gets_an_automatic_junction() {
        // Wire 0 runs across; wire 1 comes down onto its middle.
        let mut s = Sheet {
            wires: vec![wire(&[(0.0, 0.0), (100.0, 0.0)]), wire(&[(50.0, -50.0), (50.0, 0.0)])],
            ..Sheet::default()
        };
        assert_eq!(refresh_auto_junctions(&mut s), 1);
        assert_eq!(
            s.junctions,
            vec![Junction {
                color: None,
                locked: false,
                size: Default::default(),
                pos: [50.0, 0.0],
                auto: true
            }]
        );
    }

    #[test]
    fn the_snap_distance_is_the_reach_of_the_hotspots() {
        let s = Sheet {
            wires: vec![wire(&[(0.0, 0.0), (100.0, 0.0)])],
            ..Sheet::default()
        };
        // The cursor is 5 units from the wire end: out of reach at 4, snapped at 6.
        assert_eq!(hotspot(&s, pos2(5.0, 0.0), 4.0), None);
        assert_eq!(hotspot(&s, pos2(5.0, 0.0), 6.0), Some(pos2(0.0, 0.0)));
    }

    #[test]
    fn t_join_is_found_from_the_crossing_wire_too() {
        // The new wire runs across the existing end at (50, 0).
        let mut s = Sheet {
            wires: vec![wire(&[(50.0, -50.0), (50.0, 0.0)]), wire(&[(0.0, 0.0), (100.0, 0.0)])],
            ..Sheet::default()
        };
        assert_eq!(refresh_auto_junctions(&mut s), 1);
        assert_eq!(s.junctions[0].pos, [50.0, 0.0]);
    }

    #[test]
    fn end_to_end_and_crossing_wires_get_no_junction() {
        let mut s = Sheet {
            wires: vec![
                wire(&[(0.0, 0.0), (100.0, 0.0)]),
                wire(&[(100.0, 0.0), (100.0, 50.0)]),
                wire(&[(20.0, -20.0), (20.0, 20.0)]),
            ],
            ..Sheet::default()
        };
        assert!(junction_spots(&s).is_empty(), "end to end is a plain connection; a crossing is not connected");
        assert_eq!(refresh_auto_junctions(&mut s), 0);
        assert!(s.junctions.is_empty());
    }

    #[test]
    fn three_ends_at_one_point_get_a_junction() {
        // Three wire ends meet at (100, 0) and nothing runs through it.
        let s = Sheet {
            wires: vec![
                wire(&[(0.0, 0.0), (100.0, 0.0)]),
                wire(&[(100.0, 0.0), (100.0, 50.0)]),
                wire(&[(200.0, 0.0), (100.0, 0.0)]),
            ],
            ..Sheet::default()
        };
        assert_eq!(junction_spots(&s), vec![pos2(100.0, 0.0)]);
    }

    #[test]
    fn automatic_junction_goes_when_the_t_goes_and_manual_dots_stay() {
        let mut s = Sheet {
            wires: vec![wire(&[(0.0, 0.0), (100.0, 0.0)]), wire(&[(50.0, -50.0), (50.0, 0.0)])],
            junctions: vec![
                Junction {
                    color: None,
                    locked: false,
                    size: Default::default(),
                    pos: [50.0, 0.0],
                    auto: false,
                },
                Junction {
                    color: None,
                    locked: false,
                    size: Default::default(),
                    pos: [70.0, 0.0],
                    auto: true,
                },
            ],
            ..Sheet::default()
        };
        // The manual dot at (50, 0) stays; the automatic one at (70, 0) has no T and goes.
        assert_eq!(refresh_auto_junctions(&mut s), 1);
        assert_eq!(
            s.junctions,
            vec![Junction {
                color: None,
                locked: false,
                size: Default::default(),
                pos: [50.0, 0.0],
                auto: false
            }]
        );
        // The stem is pulled away: the manual dot is still there, nothing is added.
        s.wires[1] = wire(&[(50.0, -50.0), (50.0, -10.0)]);
        assert_eq!(refresh_auto_junctions(&mut s), 0);
        assert_eq!(s.junctions.len(), 1);
    }

    #[test]
    fn junction_is_not_added_twice() {
        let mut s = Sheet {
            wires: vec![wire(&[(0.0, 0.0), (100.0, 0.0)]), wire(&[(50.0, -50.0), (50.0, 0.0)])],
            junctions: vec![Junction::at([50.0, 0.0])],
            ..Sheet::default()
        };
        assert_eq!(refresh_auto_junctions(&mut s), 0);
        assert_eq!(s.junctions.len(), 1);
        assert!(!s.junctions[0].auto);
    }

    #[test]
    fn port_and_bus_entry_ends_are_connection_points() {
        let s = Sheet {
            ports: vec![Port {
                locked: false,
                pos: [10.0, 10.0],
                name: "A".into(),
                io: PortIo::Input,
                rot: 0,
                width: 40.0,
                style: None,
            }],
            bus_entries: vec![BusEntry {
                locked: false,
                a: [30.0, 0.0],
                b: [40.0, 10.0],
            }],
            ..Sheet::default()
        };
        assert!(is_connection_point(&s, pos2(10.0, 10.0)));
        assert!(is_connection_point(&s, pos2(40.0, 10.0)));
        assert!(!is_connection_point(&s, pos2(0.0, 0.0)));
    }
}
