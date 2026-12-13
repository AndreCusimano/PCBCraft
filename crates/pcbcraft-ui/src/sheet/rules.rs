//! Electrical rules check for a schematic sheet.

use super::connect::{no_erc_at, object_point, on_wire};
use super::geom::{p2, pins_world};
use crate::model::*;

/// Electrical check of a sheet. Level 0 = error, 1 = warning, 2 = info.
pub fn check(sheet: &Sheet) -> Vec<(u8, String)> {
    let mut out = vec![];
    let mut seen: Vec<&str> = vec![];
    for p in &sheet.parts {
        if sheet.is_power(p) || p.designator.is_empty() {
            continue;
        }
        if seen.contains(&p.designator.as_str()) {
            out.push((0, format!("Duplicate component designator {}", p.designator)));
        } else {
            seen.push(&p.designator);
        }
    }
    for (pi, p) in sheet.parts.iter().enumerate() {
        for (n, pin) in pins_world(sheet, p).iter().enumerate() {
            let on_other_pin = sheet
                .parts
                .iter()
                .enumerate()
                .any(|(qi, q)| qi != pi && pins_world(sheet, q).iter().any(|x| x.distance(*pin) < 0.5));
            let connected = on_wire(sheet, *pin) || on_other_pin || object_point(sheet, *pin);
            if !connected && !no_erc_at(sheet, *pin) {
                let who = if sheet.is_power(p) { p.value.clone() } else { p.designator.clone() };
                out.push((1, format!("Unconnected pin {}-{}", who, n + 1)));
            }
        }
    }
    for l in &sheet.labels {
        if !on_wire(sheet, p2(l.pos)) && !object_point(sheet, p2(l.pos)) {
            out.push((1, format!("Net label {} is not attached to a wire", l.text)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(symbol: &str, x: f32, y: f32, des: &str, value: &str) -> Part {
        Part {
            uid: 0,
            symbol: symbol.into(),
            pos: [x, y],
            rot: 0,
            designator: des.into(),
            value: value.into(),
            description: String::new(),
            component: String::new(),
            mirror_x: false,
            mirror_y: false,
            part: 0,
            params: vec![],
            ..Default::default()
        }
    }

    fn wire(pts: &[(f32, f32)]) -> Wire {
        Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: pts.iter().map(|&(x, y)| [x, y]).collect(),
        }
    }

    fn sheet(parts: Vec<Part>, wires: Vec<Wire>, labels: Vec<NetLabel>) -> Sheet {
        let mut s = Sheet {
            parts,
            wires,
            labels,
            ..Sheet::default()
        };
        s.ensure_defs();
        s
    }

    #[test]
    fn demo_sheet_reports_four_unconnected_chip_pins_today() {
        // Recorded result: only U1 pins 3, 5, 6 and 7 are left open in the demo.
        let got = check(&demo_sheet());
        let want: Vec<(u8, String)> = ["U1-3", "U1-5", "U1-6", "U1-7"].iter().map(|p| (1, format!("Unconnected pin {p}"))).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn empty_sheet_has_no_problems() {
        assert!(check(&Sheet::default()).is_empty());
    }

    #[test]
    fn duplicate_designator_is_an_error() {
        let s = sheet(
            vec![part("Resistor", 100.0, 100.0, "R1", "10k"), part("Resistor", 100.0, 200.0, "R1", "1k")],
            vec![wire(&[(80.0, 100.0), (120.0, 100.0)]), wire(&[(80.0, 200.0), (120.0, 200.0)])],
            vec![],
        );
        let errors: Vec<String> = check(&s).into_iter().filter(|m| m.0 == 0).map(|m| m.1).collect();
        assert_eq!(errors, vec!["Duplicate component designator R1".to_string()]);
    }

    #[test]
    fn unwired_pins_are_warnings() {
        let s = sheet(vec![part("Resistor", 100.0, 100.0, "R1", "10k")], vec![], vec![]);
        assert_eq!(
            check(&s),
            vec![(1, "Unconnected pin R1-1".to_string()), (1, "Unconnected pin R1-2".to_string())]
        );
    }

    #[test]
    fn pin_on_a_wire_is_connected() {
        let s = sheet(
            vec![part("Resistor", 100.0, 100.0, "R1", "10k")],
            vec![wire(&[(80.0, 100.0), (120.0, 100.0)])],
            vec![],
        );
        assert!(check(&s).is_empty());
    }

    #[test]
    fn pin_touching_another_part_pin_is_connected() {
        // R1 pin 2 and R2 pin 1 meet at (120, 100); the outer pins stay open.
        let s = sheet(
            vec![part("Resistor", 100.0, 100.0, "R1", "10k"), part("Resistor", 140.0, 100.0, "R2", "10k")],
            vec![],
            vec![],
        );
        assert_eq!(
            check(&s),
            vec![(1, "Unconnected pin R1-1".to_string()), (1, "Unconnected pin R2-2".to_string())]
        );
    }

    #[test]
    fn unwired_power_port_is_named_by_its_net() {
        let s = sheet(vec![part("Power Port", 100.0, 100.0, "", "VCC")], vec![], vec![]);
        assert_eq!(check(&s), vec![(1, "Unconnected pin VCC-1".to_string())]);
    }

    #[test]
    fn net_label_off_a_wire_is_a_warning() {
        let s = sheet(
            vec![],
            vec![],
            vec![NetLabel {
                locked: false,
                rot: 0,
                pos: [50.0, 50.0],
                text: "OUT".into(),
                style: None,
            }],
        );
        assert_eq!(check(&s), vec![(1, "Net label OUT is not attached to a wire".to_string())]);
    }

    #[test]
    fn net_label_on_a_wire_is_fine() {
        let s = sheet(
            vec![],
            vec![wire(&[(0.0, 0.0), (100.0, 0.0)])],
            vec![NetLabel {
                locked: false,
                rot: 0,
                pos: [50.0, 0.0],
                text: "OUT".into(),
                style: None,
            }],
        );
        assert!(check(&s).is_empty());
    }

    #[test]
    fn pin_on_a_port_or_bus_entry_end_is_connected() {
        // R1 pin 1 at (80, 100) meets a port; pin 2 at (120, 100) meets a bus entry end.
        let mut s = sheet(vec![part("Resistor", 100.0, 100.0, "R1", "10k")], vec![], vec![]);
        s.ports.push(Port {
            locked: false,
            pos: [80.0, 100.0],
            name: "IN".into(),
            io: PortIo::Input,
            rot: 0,
            width: 40.0,
            style: None,
        });
        s.bus_entries.push(BusEntry {
            locked: false,
            a: [110.0, 90.0],
            b: [120.0, 100.0],
        });
        assert!(check(&s).is_empty());
    }

    #[test]
    fn no_erc_marker_silences_the_pin_warning() {
        let mut s = sheet(vec![part("Resistor", 100.0, 100.0, "R1", "10k")], vec![], vec![]);
        s.no_ercs.push(NoErc {
            color: None,
            locked: false,
            suppress: vec![],
            pos: [80.0, 100.0],
        });
        assert_eq!(check(&s), vec![(1, "Unconnected pin R1-2".to_string())]);
    }

    #[test]
    fn off_sheet_connector_connects_a_label() {
        let mut s = sheet(
            vec![],
            vec![],
            vec![NetLabel {
                locked: false,
                rot: 0,
                pos: [50.0, 50.0],
                text: "OUT".into(),
                style: None,
            }],
        );
        s.off_sheets.push(OffSheet {
            locked: false,
            pos: [50.0, 50.0],
            name: "OUT".into(),
            rot: 0,
            style: None,
        });
        assert!(check(&s).is_empty());
    }
}
