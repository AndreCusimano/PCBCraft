//! Tests of `netlist::extract` (connectivity rules, naming, hierarchy, the demo workspace).

use crate::library::Library;
use crate::model::*;
use crate::netlist::extract_build::natural_cmp;
use crate::netlist::net_numbers::assign_net_numbers;
use crate::netlist::{extract, Netlist, NlNet, PinRef, SchLocation};
use std::cmp::Ordering;

fn lib() -> Library {
    // Not persisted: only the built-in components.
    Library::open(std::env::temp_dir().join("pcbcraft-netlist-tests-unused"), false)
}

fn part(symbol: &str, des: &str, value: &str, x: f32, y: f32, rot: u8) -> Part {
    Part {
        uid: 0,
        symbol: symbol.into(),
        pos: [x, y],
        rot,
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

/// A resistor at (x, y), rot 0: pin 1 at (x-20, y), pin 2 at (x+20, y).
fn res(des: &str, x: f32, y: f32) -> Part {
    part("Resistor", des, "10k", x, y, 0)
}

fn wire(pts: &[[f32; 2]]) -> Wire {
    Wire {
        color: None,
        locked: false,
        width: Default::default(),
        net_no: 0,
        points: pts.to_vec(),
    }
}

fn label(x: f32, y: f32, text: &str) -> NetLabel {
    NetLabel {
        locked: false,
        rot: 0,
        pos: [x, y],
        text: text.into(),
        style: None,
    }
}

fn port(x: f32, y: f32, name: &str) -> Port {
    Port {
        locked: false,
        pos: [x, y],
        name: name.into(),
        io: PortIo::default(),
        rot: 0,
        width: 40.0,
        style: None,
    }
}

fn sheet(parts: Vec<Part>, wires: Vec<Wire>) -> Sheet {
    let mut s = Sheet {
        parts,
        wires,
        ..Sheet::default()
    };
    s.ensure_defs();
    s
}

fn doc(id: u64, name: &str, s: Sheet) -> Document {
    Document {
        id,
        name: name.into(),
        kind: DocKind::Sheet(Box::new(s)),
    }
}

fn project(docs: Vec<Document>) -> Project {
    Project {
        docs,
        ..Project::new("Test.PrjPcb".into())
    }
}

fn net_of<'a>(nl: &'a Netlist, des: &str, pin: &str) -> &'a NlNet {
    nl.nets
        .iter()
        .find(|n| n.pins.iter().any(|p| p.designator == des && p.pin == pin))
        .unwrap_or_else(|| panic!("{des}.{pin} is on no net"))
}

fn pins_str(v: &[PinRef]) -> Vec<String> {
    v.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect()
}

fn has_pin(n: &NlNet, des: &str, pin: &str) -> bool {
    n.pins.iter().any(|p| p.designator == des && p.pin == pin)
}

#[test]
fn two_resistors_in_series_with_a_wire() {
    let s = sheet(
        vec![res("R1", 100.0, 100.0), res("R2", 160.0, 100.0)],
        vec![wire(&[[120.0, 100.0], [140.0, 100.0]])],
    );
    let mut p = project(vec![doc(1, "A.SchDoc", s)]);
    assign_net_numbers(&mut p);
    let nl = extract(&p, &lib());
    let n = net_of(&nl, "R1", "2");
    assert_eq!(pins_str(&n.pins), vec!["R1.2", "R2.1"]);
    assert_eq!(n.name, "Net1");
    assert!(!n.named);
    assert_eq!(pins_str(&nl.unconnected), vec!["R1.1", "R2.2"]);
    assert!(nl.warnings.is_empty());
    assert_eq!(nl.components.len(), 2);
}

#[test]
fn an_automatic_net_never_takes_a_name_a_label_already_uses() {
    // R1-R2 is wire 1 (automatic Net1); R3-R4 carries the typed label "Net1". The automatic net must not
    // also be called Net1: it takes the next free number instead.
    let mut s = sheet(
        vec![
            res("R1", 100.0, 100.0),
            res("R2", 160.0, 100.0),
            res("R3", 100.0, 200.0),
            res("R4", 160.0, 200.0),
        ],
        vec![wire(&[[120.0, 100.0], [140.0, 100.0]]), wire(&[[120.0, 200.0], [140.0, 200.0]])],
    );
    s.labels.push(label(130.0, 200.0, "Net1"));
    let mut p = project(vec![doc(1, "A.SchDoc", s)]);
    assign_net_numbers(&mut p);
    let nl = extract(&p, &lib());
    let typed = net_of(&nl, "R3", "2");
    assert_eq!(typed.name, "Net1");
    assert!(typed.named);
    let auto = net_of(&nl, "R1", "2");
    assert_ne!(auto.name, "Net1", "{:?}", nl.nets.iter().map(|n| n.name.as_str()).collect::<Vec<_>>());
    assert!(auto.name.starts_with("Net") && !auto.named);
    let names: Vec<&str> = nl.nets.iter().map(|n| n.name.as_str()).collect();
    let mut uniq = names.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(uniq.len(), names.len(), "net names are unique: {names:?}");
}

#[test]
fn t_junction_connects_a_wire_end_to_the_middle_of_another() {
    // Wire A runs along y = 0; wire B starts on A's interior at (50, 0).
    let s = sheet(
        vec![res("R1", 70.0, 50.0), res("R2", 120.0, 0.0)],
        vec![wire(&[[0.0, 0.0], [100.0, 0.0]]), wire(&[[50.0, 0.0], [50.0, 50.0]])],
    );
    let nl = extract(&project(vec![doc(1, "A.SchDoc", s)]), &lib());
    // R1.1 sits on B's end, R2.1 on A's end: one net.
    let n = net_of(&nl, "R1", "1");
    assert!(has_pin(n, "R2", "1"), "{:?}", pins_str(&n.pins));
    assert_eq!(n.pins.len(), 2);
}

#[test]
fn wire_ends_that_meet_are_one_net_without_a_dot() {
    // Wire A ends on R2's pin 1 and on the corner where wire B starts; B ends on R1's pin 2.
    // No junction dot is drawn there (two ends only), and the net still joins R2.1 to R1.2.
    let s = sheet(
        vec![res("R1", 80.0, 50.0), res("R2", 120.0, 0.0)],
        vec![wire(&[[0.0, 0.0], [100.0, 0.0]]), wire(&[[100.0, 0.0], [100.0, 50.0]])],
    );
    let nl = extract(&project(vec![doc(1, "A.SchDoc", s)]), &lib());
    let n = net_of(&nl, "R2", "1");
    assert!(has_pin(n, "R1", "2"), "{:?}", pins_str(&n.pins));
    assert_eq!(n.pins.len(), 2);
}

#[test]
fn crossing_wires_do_not_connect_without_a_junction() {
    // A along y = 0 from x 0 to 100; B along x = 50 from y -50 to 50: they cross at (50, 0).
    let s = |junction: bool| {
        let mut s = sheet(vec![], vec![wire(&[[0.0, 0.0], [100.0, 0.0]]), wire(&[[50.0, -50.0], [50.0, 50.0]])]);
        s.labels = vec![label(0.0, 0.0, "A"), label(50.0, 50.0, "B")];
        if junction {
            s.junctions = vec![Junction::at([50.0, 0.0])];
        }
        s
    };
    let nl = extract(&project(vec![doc(1, "A.SchDoc", s(false))]), &lib());
    assert!(nl.net("A").is_some() && nl.net("B").is_some());
    assert!(nl.warnings.is_empty());

    let nl = extract(&project(vec![doc(1, "A.SchDoc", s(true))]), &lib());
    assert!(nl.net("A").is_some());
    assert!(nl.net("B").is_none(), "the junction should join A and B into one net");
    assert_eq!(nl.warnings.len(), 1);
    assert_eq!(nl.warnings[0].0, "Net has names A and B");
}

#[test]
fn an_anchor_moves_the_text_and_never_the_connection() {
    // The label and port anchors change only where the text or the body is drawn: every anchor gives the same netlist.
    let mut s = sheet(
        vec![res("R1", 70.0, 0.0), res("R2", 130.0, 0.0)],
        vec![wire(&[[0.0, 0.0], [50.0, 0.0]]), wire(&[[100.0, 0.0], [150.0, 0.0]])],
    );
    s.labels = vec![label(0.0, 0.0, "NET1"), label(150.0, 0.0, "NET1")];
    s.ports = vec![port(25.0, 0.0, "NET1")];
    s.off_sheets = vec![OffSheet {
        locked: false,
        pos: [125.0, 0.0],
        name: "NET1".into(),
        rot: 0,
        style: None,
    }];
    let before = extract(&project(vec![doc(1, "A.SchDoc", s.clone())]), &lib());
    assert!(before.net("NET1").is_some_and(|n| has_pin(n, "R1", "1") && has_pin(n, "R2", "1")));
    for align in [TbAlign::Left, TbAlign::Center, TbAlign::Right] {
        for valign in [TbVAlign::Top, TbVAlign::Middle, TbVAlign::Bottom] {
            let style = TextStyle {
                align,
                valign,
                ..TextStyle::default()
            };
            let mut t = s.clone();
            for l in &mut t.labels {
                l.style = Some(style.clone());
            }
            for p in &mut t.ports {
                p.style = Some(style.clone());
            }
            for o in &mut t.off_sheets {
                o.style = Some(style.clone());
            }
            let after = extract(&project(vec![doc(1, "A.SchDoc", t)]), &lib());
            assert_eq!(after, before, "{align:?} {valign:?} changed the netlist");
        }
    }
}

#[test]
fn label_joins_two_separate_wires() {
    // W1 and W2 do not touch; the labels NET1 at both ends join them.
    let mut s = sheet(
        vec![res("R1", 70.0, 0.0), res("R2", 130.0, 0.0)],
        vec![wire(&[[0.0, 0.0], [50.0, 0.0]]), wire(&[[100.0, 0.0], [150.0, 0.0]])],
    );
    s.labels = vec![label(0.0, 0.0, "NET1"), label(150.0, 0.0, "NET1")];
    let nl = extract(&project(vec![doc(1, "A.SchDoc", s)]), &lib());
    let n = nl.net("NET1").expect("NET1 net");
    assert!(has_pin(n, "R1", "1") && has_pin(n, "R2", "1"), "{:?}", pins_str(&n.pins));
    assert!(n.named);
}

#[test]
fn same_label_on_two_sheets_joins_like_ports() {
    let build = |use_ports: bool| {
        let mk = |r: &str| {
            let mut s = sheet(vec![res(r, 70.0, 0.0)], vec![wire(&[[0.0, 0.0], [50.0, 0.0]])]);
            if use_ports {
                s.ports = vec![port(0.0, 0.0, "P")];
            } else {
                s.labels = vec![label(0.0, 0.0, "X")];
            }
            s
        };
        project(vec![doc(1, "A.SchDoc", mk("R1")), doc(2, "B.SchDoc", mk("R2"))])
    };

    let nl = extract(&build(false), &lib());
    let r1 = net_of(&nl, "R1", "1");
    let r2 = net_of(&nl, "R2", "1");
    assert_eq!(r1.name, "X");
    assert_eq!(r2.name, "X");
    assert!(has_pin(r1, "R2", "1"), "net labels are global: one name, one net");
    assert_eq!(nl.nets.iter().filter(|n| n.name == "X").count(), 1);

    let nl = extract(&build(true), &lib());
    let n = net_of(&nl, "R1", "1");
    assert_eq!(n.name, "P");
    assert!(has_pin(n, "R2", "1"), "flat ports with one name must join");
    assert_eq!(nl.nets.iter().filter(|n| n.name == "P").count(), 1);
}

#[test]
fn hierarchical_port_joins_the_parent_entry() {
    let mut top = sheet(vec![res("R1", 70.0, 120.0)], vec![wire(&[[50.0, 120.0], [100.0, 120.0]])]);
    top.sheet_symbols = vec![SheetSymbol {
        locked: false,
        pos: [100.0, 100.0],
        size: [60.0, 40.0],
        designator: "S1".into(),
        child: "Child.SchDoc".into(),
        entries: vec![SheetEntry {
            name: "IN".into(),
            side: EntrySide::Left,
            offset: 20.0,
            io: PortIo::default(),
            len: None,
        }],
        colours: Default::default(),
        link: Default::default(),
    }];
    let mut child = sheet(vec![res("R2", 50.0, 0.0)], vec![wire(&[[0.0, 0.0], [30.0, 0.0]])]);
    child.ports = vec![port(0.0, 0.0, "IN")];
    let nl = extract(&project(vec![doc(1, "Top.SchDoc", top), doc(2, "Child.SchDoc", child)]), &lib());
    let n = net_of(&nl, "R1", "1");
    assert!(has_pin(n, "R2", "1"), "{:?}", pins_str(&n.pins));
    assert_eq!(n.name, "IN");
    assert!(nl.warnings.is_empty());
    assert!(nl.floating.is_empty());
}

#[test]
fn sheet_symbol_with_a_missing_child_warns() {
    let mut top = sheet(vec![], vec![]);
    top.sheet_symbols = vec![SheetSymbol {
        locked: false,
        pos: [100.0, 100.0],
        size: [60.0, 40.0],
        designator: "S1".into(),
        child: "Gone.SchDoc".into(),
        entries: vec![],
        colours: Default::default(),
        link: Default::default(),
    }];
    let nl = extract(&project(vec![doc(1, "Top.SchDoc", top)]), &lib());
    assert_eq!(nl.warnings.len(), 1);
    assert!(nl.warnings[0].0.contains("Gone.SchDoc"));
    assert_eq!(nl.warnings[0].1, Some(SchLocation { doc: 1, pos: [100.0, 100.0] }));
}

#[test]
fn ground_symbols_join_globally() {
    let a = sheet(vec![part("Ground Port", "", "GND", 0.0, 0.0, 0), res("R1", 20.0, 0.0)], vec![]);
    let b = sheet(vec![part("Ground Port", "", "GND", 0.0, 50.0, 0), res("R2", 20.0, 50.0)], vec![]);
    let nl = extract(&project(vec![doc(1, "A.SchDoc", a), doc(2, "B.SchDoc", b)]), &lib());
    let n = net_of(&nl, "R1", "1");
    assert!(has_pin(n, "R2", "1"), "{:?}", pins_str(&n.pins));
    assert_eq!(n.name, "GND");
    assert!(n.named && n.has_power_port);
    // Power symbols are not components.
    assert_eq!(nl.components.iter().map(|c| c.designator.as_str()).collect::<Vec<_>>(), vec!["R1", "R2"]);
}

#[test]
fn automatic_names_and_natural_pin_order() {
    // R2.2 and R10.2 joined by a wire: the first pin in natural order is R2.2.
    let s = sheet(
        vec![res("R2", 100.0, 0.0), res("R10", 100.0, 50.0), res("R1", 20.0, 100.0)],
        vec![
            wire(&[[120.0, 0.0], [140.0, 0.0], [140.0, 50.0], [120.0, 50.0]]),
            wire(&[[40.0, 100.0], [60.0, 100.0]]),
        ],
    );
    let mut p = project(vec![doc(1, "A.SchDoc", s)]);
    assign_net_numbers(&mut p);
    let nl = extract(&p, &lib());
    let n = net_of(&nl, "R2", "2");
    assert_eq!(pins_str(&n.pins), vec!["R2.2", "R10.2"]);
    assert_eq!(n.name, "Net1");
    assert!(!n.named);
    // A single pin on a wire that goes nowhere is still a net.
    let single = net_of(&nl, "R1", "2");
    assert_eq!(pins_str(&single.pins), vec!["R1.2"]);
    assert_eq!(single.name, "Net2");
    assert_eq!(nl.nets.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), vec!["Net1", "Net2"]);
}

#[test]
fn a_port_joins_the_wires_on_both_of_its_ends() {
    // Port SIG at (0,0), 40 long: its far end is (40,0). A wire on each end, each labelled, is one net.
    let mut s = sheet(vec![], vec![wire(&[[40.0, 0.0], [100.0, 0.0]]), wire(&[[0.0, 0.0], [0.0, 50.0]])]);
    s.ports = vec![port(0.0, 0.0, "SIG")];
    s.labels = vec![label(100.0, 0.0, "X"), label(0.0, 50.0, "Y")];
    let nl = extract(&project(vec![doc(1, "A.SchDoc", s)]), &lib());
    assert!(
        nl.net("X").is_none() && nl.net("Y").is_none(),
        "both labels are on the port's net: {:?}",
        nl.nets.iter().map(|n| &n.name).collect::<Vec<_>>()
    );
    assert!(nl.floating.is_empty());
}

#[test]
fn label_touching_nothing_is_floating() {
    let mut s = sheet(vec![], vec![]);
    s.labels = vec![label(500.0, 500.0, "LONE")];
    let nl = extract(&project(vec![doc(1, "A.SchDoc", s)]), &lib());
    assert_eq!(nl.floating, vec![("LONE".to_string(), SchLocation { doc: 1, pos: [500.0, 500.0] })]);
    assert!(nl.net("LONE").is_none());
}

#[test]
fn unconnected_pins_are_listed_and_do_not_make_nets() {
    let s = sheet(vec![res("R1", 100.0, 100.0)], vec![]);
    let nl = extract(&project(vec![doc(1, "A.SchDoc", s)]), &lib());
    assert!(nl.nets.is_empty());
    assert_eq!(pins_str(&nl.unconnected), vec!["R1.1", "R1.2"]);
}

#[test]
fn two_names_on_one_net_keep_the_first_and_warn() {
    // Two labels of the same rank, "B" and "A", on one wire: "A" (alphabetically first) is kept
    // and the warning names both.
    let mut s = sheet(vec![], vec![wire(&[[0.0, 0.0], [100.0, 0.0]])]);
    s.labels = vec![label(0.0, 0.0, "B"), label(100.0, 0.0, "A")];
    let nl = extract(&project(vec![doc(1, "A.SchDoc", s)]), &lib());
    assert_eq!(nl.nets.len(), 1);
    assert_eq!(nl.nets[0].name, "A");
    assert_eq!(nl.warnings.len(), 1);
    assert_eq!(nl.warnings[0].0, "Net has names A and B");
}

#[test]
fn natural_order_of_names() {
    assert_eq!(natural_cmp("R2", "R10"), Ordering::Less);
    assert_eq!(natural_cmp("R02", "R2"), Ordering::Equal);
    assert_eq!(natural_cmp("A", "B"), Ordering::Less);
    assert_eq!(natural_cmp("", "A"), Ordering::Less);
}

#[test]
fn demo_workspace_netlist() {
    let mut ws = demo_workspace();
    crate::netlist::net_numbers::assign_all(&mut ws);
    let project = ws.projects.iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap();
    let nl = extract(project, &lib());

    let names: Vec<&str> = nl.nets.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, vec!["GND", "Net2", "Net8", "OUT", "VCC"]);
    let desig: Vec<&str> = nl.components.iter().map(|c| c.designator.as_str()).collect();
    assert_eq!(desig, vec!["C1", "C2", "D1", "R1", "R2", "U1"]);
    assert!(nl.warnings.is_empty(), "{:?}", nl.warnings);
    assert!(nl.floating.is_empty());

    let vcc = nl.net("VCC").unwrap();
    assert!(vcc.has_power_port && vcc.named);
    assert_eq!(pins_str(&vcc.pins), vec!["C2.1", "R1.1", "U1.1"]);
    let gnd = nl.net("GND").unwrap();
    assert!(gnd.has_power_port);
    assert_eq!(pins_str(&gnd.pins), vec!["C1.2", "C2.2", "D1.2", "U1.4"]);
    assert_eq!(pins_str(&nl.net("OUT").unwrap().pins), vec!["R2.1", "U1.8"]);
    assert_eq!(pins_str(&nl.net("Net2").unwrap().pins), vec!["C1.1", "R1.2", "U1.2"]);
    assert_eq!(pins_str(&nl.net("Net8").unwrap().pins), vec!["D1.1", "R2.2"]);
    // U1 pins 3, 5, 6 and 7 have nothing on them.
    assert_eq!(pins_str(&nl.unconnected), vec!["U1.3", "U1.5", "U1.6", "U1.7"]);
    // The Sensor project's schematic is empty.
    let sensor = ws.projects.iter().find(|p| p.name == "Sensor_V2.PrjPcb").unwrap();
    let empty = extract(sensor, &lib());
    assert!(empty.nets.is_empty() && empty.components.is_empty());
}

/// The net of R1's pin 1 when a power port named `value` of symbol `symbol` sits on it (no wire).
fn power_port_net(symbol: &str, value: &str) -> NlNet {
    let s = sheet(vec![part(symbol, "", value, 0.0, 0.0, 0), res("R1", 20.0, 0.0)], vec![]);
    let nl = extract(&project(vec![doc(1, "A.SchDoc", s)]), &lib());
    net_of(&nl, "R1", "1").clone()
}

#[test]
fn power_port_text_names_its_net() {
    // A port placed with the default name, then renamed in Properties.
    let n = power_port_net("Power Port", "VCC");
    assert_eq!((n.name.as_str(), n.named, n.has_power_port), ("VCC", true, true));
    let n = power_port_net("Power Port", "+3V3");
    assert_eq!(n.name, "+3V3");
    // Changing the shape keeps the name.
    let n = power_port_net("Arrow Port", "+3V3");
    assert_eq!(n.name, "+3V3");
    let n = power_port_net("Signal Ground", "AGND");
    assert_eq!((n.name.as_str(), n.has_power_port), ("AGND", true));
}

#[test]
fn old_power_symbol_keeps_its_stored_name() {
    // A file saved with the "+5" symbol and the name "+5V" reads as the net "+5V".
    let n = power_port_net("Power Port +5", "+5V");
    assert_eq!(n.name, "+5V");
    assert!(n.has_power_port);
}
