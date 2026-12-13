//! Tests of the persistent schematic net numbers (`net_numbers`) and of the names they give (`extract`).

use crate::library::Library;
use crate::model::*;
use crate::netlist::net_numbers::assign_net_numbers;
use crate::netlist::{extract, Netlist, NlNet};

fn lib() -> Library {
    Library::open(std::env::temp_dir().join("pcbcraft-netlist-tests-unused"), false)
}

/// A resistor at (x, y), rot 0: pin 1 at (x-20, y), pin 2 at (x+20, y).
fn res(des: &str, x: f32, y: f32) -> Part {
    Part {
        uid: 0,
        symbol: "Resistor".into(),
        pos: [x, y],
        rot: 0,
        designator: des.into(),
        value: "10k".into(),
        description: String::new(),
        component: String::new(),
        mirror_x: false,
        mirror_y: false,
        part: 0,
        params: vec![],
        ..Default::default()
    }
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

fn sheet(parts: Vec<Part>, wires: Vec<Wire>) -> Sheet {
    let mut s = Sheet {
        parts,
        wires,
        ..Sheet::default()
    };
    s.ensure_defs();
    s
}

fn project(docs: Vec<(u64, &str, Sheet)>) -> Project {
    Project {
        docs: docs
            .into_iter()
            .map(|(id, name, s)| Document {
                id,
                name: name.into(),
                kind: DocKind::Sheet(Box::new(s)),
            })
            .collect(),
        ..Project::new("Test.PrjPcb".into())
    }
}

fn wires_of(p: &Project, doc: usize) -> Vec<u32> {
    match &p.docs[doc].kind {
        DocKind::Sheet(s) => s.wires.iter().map(|w| w.net_no).collect(),
        _ => vec![],
    }
}

/// The net with the pin `des.pin`.
fn net_of<'a>(nl: &'a Netlist, des: &str, pin: &str) -> &'a NlNet {
    nl.nets
        .iter()
        .find(|n| n.pins.iter().any(|p| p.designator == des && p.pin == pin))
        .unwrap_or_else(|| panic!("{des}.{pin} is on no net"))
}

fn name_of(p: &Project, des: &str, pin: &str) -> String {
    net_of(&extract(p, &lib()), des, pin).name.clone()
}

#[test]
fn a_new_wire_gets_net1() {
    // R1 pin 2 at (120, 100); the wire starts on it.
    let mut p = project(vec![(
        1,
        "A.SchDoc",
        sheet(vec![res("R1", 100.0, 100.0)], vec![wire(&[[120.0, 100.0], [140.0, 100.0]])]),
    )]);
    assign_net_numbers(&mut p);
    assert_eq!(wires_of(&p, 0), vec![1]);
    assert_eq!(p.next_net_no, 1);
    assert_eq!(name_of(&p, "R1", "2"), "Net1");
}

#[test]
fn a_second_separate_wire_gets_net2() {
    let mut p = project(vec![(
        1,
        "A.SchDoc",
        sheet(
            vec![res("R1", 100.0, 100.0), res("R3", 100.0, 200.0)],
            vec![wire(&[[120.0, 100.0], [140.0, 100.0]]), wire(&[[120.0, 200.0], [140.0, 200.0]])],
        ),
    )]);
    assign_net_numbers(&mut p);
    assert_eq!(wires_of(&p, 0), vec![1, 2]);
    assert_eq!(name_of(&p, "R1", "2"), "Net1");
    assert_eq!(name_of(&p, "R3", "2"), "Net2");
}

#[test]
fn joining_two_nets_keeps_the_smaller_number() {
    // The first two wires are numbered already (Net1, Net2); the joining wire is the new one.
    let mut w1 = wire(&[[120.0, 100.0], [140.0, 100.0]]);
    w1.net_no = 1;
    let mut w2 = wire(&[[120.0, 200.0], [140.0, 200.0]]);
    w2.net_no = 2;
    let mut p = project(vec![(
        1,
        "A.SchDoc",
        sheet(
            vec![res("R1", 100.0, 100.0), res("R3", 100.0, 200.0)],
            // Joins the end of the first wire to the end of the second one.
            vec![w1, w2, wire(&[[140.0, 100.0], [140.0, 200.0]])],
        ),
    )]);
    p.next_net_no = 2;
    assign_net_numbers(&mut p);
    assert_eq!(wires_of(&p, 0), vec![1, 2, 1]);
    assert_eq!(name_of(&p, "R1", "2"), "Net1");
    assert_eq!(name_of(&p, "R3", "2"), "Net1");
}

#[test]
fn splitting_a_net_gives_the_detached_part_a_new_number() {
    // One wire numbered 1 was cut in two; the second piece touches nothing else.
    let mut p = project(vec![(
        1,
        "A.SchDoc",
        sheet(
            vec![res("R1", 100.0, 100.0), res("R3", 160.0, 200.0)],
            vec![wire(&[[120.0, 100.0], [140.0, 100.0]]), wire(&[[140.0, 200.0], [160.0, 200.0]])],
        ),
    )]);
    if let DocKind::Sheet(s) = &mut p.docs[0].kind {
        s.wires[0].net_no = 1;
        s.wires[1].net_no = 1;
    }
    p.next_net_no = 1;
    assign_net_numbers(&mut p);
    assert_eq!(wires_of(&p, 0), vec![1, 2]);
    assert_eq!(p.next_net_no, 2);
    assert_eq!(name_of(&p, "R1", "2"), "Net1");
    assert_eq!(name_of(&p, "R3", "1"), "Net2");
}

#[test]
fn two_groups_with_one_number_never_share_a_name() {
    // A pasted copy of a numbered wire: same number, not connected to the original.
    let mut p = project(vec![(
        1,
        "A.SchDoc",
        sheet(
            vec![res("R1", 100.0, 100.0), res("R3", 100.0, 200.0)],
            vec![wire(&[[120.0, 100.0], [140.0, 100.0]]), wire(&[[120.0, 200.0], [140.0, 200.0]])],
        ),
    )]);
    if let DocKind::Sheet(s) = &mut p.docs[0].kind {
        s.wires[0].net_no = 3;
        s.wires[1].net_no = 3;
    }
    p.next_net_no = 3;
    assign_net_numbers(&mut p);
    let w = wires_of(&p, 0);
    assert_eq!(w[0], 3, "the first group keeps the number");
    assert_ne!(w[1], 3);
    assert_eq!(name_of(&p, "R1", "2"), "Net3");
    assert_ne!(name_of(&p, "R3", "2"), "Net3");
}

#[test]
fn a_labelled_net_keeps_its_label_name() {
    let mut s = sheet(vec![res("R1", 100.0, 100.0)], vec![wire(&[[120.0, 100.0], [140.0, 100.0]])]);
    s.labels.push(label(130.0, 100.0, "VCC"));
    let mut p = project(vec![(1, "A.SchDoc", s)]);
    assign_net_numbers(&mut p);
    assert_eq!(wires_of(&p, 0), vec![1], "the wire is numbered anyway");
    let nl = extract(&p, &lib());
    let n = net_of(&nl, "R1", "2");
    assert_eq!(n.name, "VCC");
    assert!(n.named);
}

#[test]
fn numbers_are_stable_across_save_and_load() {
    let mut p = project(vec![(
        1,
        "A.SchDoc",
        sheet(
            vec![res("R1", 100.0, 100.0), res("R3", 100.0, 200.0)],
            vec![wire(&[[120.0, 100.0], [140.0, 100.0]]), wire(&[[120.0, 200.0], [140.0, 200.0]])],
        ),
    )]);
    assign_net_numbers(&mut p);
    let before = (wires_of(&p, 0), name_of(&p, "R3", "2"), p.next_net_no);

    let json = serde_json::to_string(&p).unwrap();
    let mut back: Project = serde_json::from_str(&json).unwrap();
    assert_eq!(wires_of(&back, 0), before.0);
    assert_eq!(back.next_net_no, before.2);
    assign_net_numbers(&mut back);
    assert_eq!(wires_of(&back, 0), before.0, "loading does not renumber");
    assert_eq!(name_of(&back, "R3", "2"), before.1);
}

#[test]
fn unnumbered_files_read_and_number_on_load() {
    // A save from before net numbers: no net_no or next_net_no keys at all.
    let mut p = project(vec![(
        1,
        "A.SchDoc",
        sheet(vec![res("R1", 100.0, 100.0)], vec![wire(&[[120.0, 100.0], [140.0, 100.0]])]),
    )]);
    let json = serde_json::to_string(&p).unwrap();
    assert!(!json.contains("net_no"), "zero numbers are not written");
    assert!(!json.contains("next_net_no"));
    p = serde_json::from_str(&json).unwrap();
    assign_net_numbers(&mut p);
    assert_eq!(name_of(&p, "R1", "2"), "Net1");
}

#[test]
fn a_net_of_pins_only_is_named_above_the_counter() {
    // Two resistors whose pins touch directly, no wire: no number, so the fallback name.
    let mut p = project(vec![(1, "A.SchDoc", sheet(vec![res("R1", 100.0, 100.0), res("R2", 140.0, 100.0)], vec![]))]);
    p.next_net_no = 4;
    assign_net_numbers(&mut p);
    assert_eq!(p.next_net_no, 4, "no wire, no number handed out");
    assert_eq!(name_of(&p, "R1", "2"), "Net5");
}

#[test]
fn same_name_labels_on_two_sheets_are_one_net() {
    // Net labels are global: the same text on two sheets is one net, with no warning.
    let mut s1 = sheet(vec![res("R1", 100.0, 100.0)], vec![wire(&[[120.0, 100.0], [140.0, 100.0]])]);
    s1.labels.push(label(130.0, 100.0, "VCC"));
    let mut s2 = sheet(vec![res("R2", 100.0, 100.0)], vec![wire(&[[120.0, 100.0], [140.0, 100.0]])]);
    s2.labels.push(label(130.0, 100.0, "VCC"));
    let mut p = project(vec![(1, "A.SchDoc", s1), (2, "B.SchDoc", s2)]);
    assign_net_numbers(&mut p);
    let nl = extract(&p, &lib());
    assert_eq!(net_of(&nl, "R1", "2").name, "VCC");
    assert_eq!(net_of(&nl, "R2", "2").name, "VCC");
    assert!(std::ptr::eq(net_of(&nl, "R1", "2"), net_of(&nl, "R2", "2")));
    assert!(!nl.warnings.iter().any(|(t, _)| t.starts_with(crate::netlist::hier::SAME_NAME_WARNING)));
}

#[test]
fn power_ports_with_one_name_connect_across_sheets() {
    let mut s1 = sheet(vec![res("R1", 100.0, 100.0)], vec![wire(&[[120.0, 100.0], [140.0, 100.0]])]);
    s1.labels.clear();
    let mut s2 = sheet(vec![res("R2", 100.0, 100.0)], vec![wire(&[[120.0, 100.0], [140.0, 100.0]])]);
    s2.labels.clear();
    s2.ports.push(Port {
        locked: false,
        pos: [130.0, 100.0],
        name: "SIG".into(),
        io: PortIo::default(),
        rot: 0,
        width: 40.0,
        style: None,
    });
    s1.ports.push(Port {
        locked: false,
        pos: [130.0, 100.0],
        name: "SIG".into(),
        io: PortIo::default(),
        rot: 0,
        width: 40.0,
        style: None,
    });
    let mut p = project(vec![(1, "A.SchDoc", s1), (2, "B.SchDoc", s2)]);
    assign_net_numbers(&mut p);
    let nl = extract(&p, &lib());
    let n = net_of(&nl, "R1", "2");
    assert_eq!(n.name, "SIG");
    assert!(n.pins.iter().any(|p| p.designator == "R2" && p.pin == "2"), "R2.2 is on the same net");
}
