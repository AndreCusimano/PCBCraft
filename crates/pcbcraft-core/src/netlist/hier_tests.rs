//! Tests of the schematic hierarchy: repeated sheets, instance names, same-name warnings,
//! ECO of instanced parts and the instance view.

use crate::library::Library;
use crate::model::*;
use crate::netlist::erc::{self, ErcLevel, ErcSettings};
use crate::netlist::hier::{self, SAME_NAME_WARNING};
use crate::netlist::{eco, extract, Netlist, NlNet, PinRef};
use std::path::PathBuf;

fn lib() -> Library {
    Library::open(PathBuf::from("/nonexistent-pcbcraft-hier-test"), false)
}

fn part(uid: u64, symbol: &str, des: &str, x: f32, y: f32) -> Part {
    Part {
        uid,
        symbol: symbol.into(),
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

/// A resistor at (x, y): pin 1 at (x-20, y), pin 2 at (x+20, y).
fn res(uid: u64, des: &str, x: f32, y: f32) -> Part {
    part(uid, "Resistor", des, x, y)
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

/// A sheet symbol at (x, y) placing `child`, with one left entry per name (20 units down each).
fn sheet_symbol(des: &str, child: &str, x: f32, y: f32, entries: &[&str]) -> SheetSymbol {
    SheetSymbol {
        locked: false,
        pos: [x, y],
        size: [60.0, 40.0],
        designator: des.into(),
        child: child.into(),
        entries: entries
            .iter()
            .map(|n| SheetEntry {
                name: (*n).into(),
                side: EntrySide::Left,
                offset: 20.0,
                io: PortIo::default(),
                len: None,
            })
            .collect(),
        colours: Default::default(),
        link: Default::default(),
    }
}

/// The repeated child: R1 (uid 10) and R2 (uid 11) in series, port IN on R1's free end, label SIG
/// between them. R2's far end is open.
fn child_sheet() -> Sheet {
    let mut s = sheet(
        vec![res(10, "R1", 50.0, 0.0), res(11, "R2", 150.0, 0.0)],
        vec![wire(&[[0.0, 0.0], [30.0, 0.0]]), wire(&[[70.0, 0.0], [130.0, 0.0]])],
    );
    s.ports = vec![Port {
        locked: false,
        pos: [0.0, 0.0],
        name: "IN".into(),
        io: PortIo::default(),
        rot: 0,
        width: 40.0,
        style: None,
    }];
    s.labels = vec![NetLabel {
        locked: false,
        rot: 0,
        pos: [70.0, 0.0],
        text: "SIG".into(),
        style: None,
    }];
    s
}

/// Top sheet with two sheet symbols S1 and S2 placing `Child.SchDoc`.
fn two_instance_project() -> Project {
    let mut top = sheet(vec![], vec![]);
    top.sheet_symbols = vec![
        sheet_symbol("S1", "Child.SchDoc", 100.0, 100.0, &["IN"]),
        sheet_symbol("S2", "Child.SchDoc", 100.0, 300.0, &["IN"]),
    ];
    project(vec![doc(1, "Top.SchDoc", top), doc(2, "Child.SchDoc", child_sheet())])
}

fn designators(nl: &Netlist) -> Vec<&str> {
    nl.components.iter().map(|c| c.designator.as_str()).collect()
}

fn pins_str(v: &[PinRef]) -> Vec<String> {
    v.iter().map(|p| format!("{}.{}", p.designator, p.pin)).collect()
}

fn net_named<'a>(nl: &'a Netlist, name: &str) -> &'a NlNet {
    nl.net(name).unwrap_or_else(|| panic!("no net {name}"))
}

#[test]
fn one_instance_keeps_plain_names_and_uids() {
    let mut top = sheet(vec![], vec![]);
    top.sheet_symbols = vec![sheet_symbol("S1", "Child.SchDoc", 100.0, 100.0, &["IN"])];
    let p = project(vec![doc(1, "Top.SchDoc", top), doc(2, "Child.SchDoc", child_sheet())]);
    let nl = extract(&p, &lib());
    assert_eq!(designators(&nl), vec!["R1", "R2"]);
    assert_eq!(nl.components[0].part_uid, 10);
    assert_eq!(pins_str(&net_named(&nl, "IN").pins), vec!["R1.1"]);
    assert_eq!(pins_str(&net_named(&nl, "SIG").pins), vec!["R1.2", "R2.1"]);
    assert!(nl.warnings.is_empty(), "{:?}", nl.warnings);
    let inst = hier::instances(&p);
    assert_eq!(inst.len(), 2);
    assert!(inst.iter().all(|i| i.suffix.is_empty() && i.copies == 1));
}

#[test]
fn two_instances_get_their_own_parts_and_nets() {
    let nl = extract(&two_instance_project(), &lib());

    // Each instance has its own R1 and R2, with suffixed designators and instance uids.
    assert_eq!(designators(&nl), vec!["R1_A", "R1_B", "R2_A", "R2_B"]);
    let uids: std::collections::HashSet<u64> = nl.components.iter().map(|c| c.part_uid).collect();
    assert_eq!(uids.len(), 4, "every instance part has its own uid");
    let r1: Vec<u64> = nl
        .components
        .iter()
        .filter(|c| c.designator.starts_with("R1"))
        .map(|c| hier::source_uid(c.part_uid))
        .collect();
    assert_eq!(r1, vec![10, 10], "both instances come from workspace part 10");

    // The local net of the child is one per instance.
    assert_eq!(pins_str(&net_named(&nl, "SIG_A").pins), vec!["R1_A.2", "R2_A.1"]);
    assert_eq!(pins_str(&net_named(&nl, "SIG_B").pins), vec!["R1_B.2", "R2_B.1"]);
    assert!(nl.net("SIG").is_none());

    // The entry nets of the two symbols do not join: one pin each, each named for its instance.
    assert_eq!(pins_str(&net_named(&nl, "IN_A").pins), vec!["R1_A.1"]);
    assert_eq!(pins_str(&net_named(&nl, "IN_B").pins), vec!["R1_B.1"]);
    assert!(nl.net("IN").is_none(), "no shared parent net 'IN'");

    // One copy of the child sheet, so no same-name warning and no ERC duplicate designator.
    assert!(nl.warnings.is_empty(), "{:?}", nl.warnings);
    let v = erc::check(&two_instance_project(), &nl, &ErcSettings::standard());
    assert!(
        v.iter().all(|x| !x.message.contains("Duplicate designator")),
        "{:?}",
        v.iter().map(|x| &x.message).collect::<Vec<_>>()
    );
}

#[test]
fn instance_list_shows_the_tree_and_the_part_designators() {
    let p = two_instance_project();
    let inst = hier::instances(&p);
    assert_eq!(inst.len(), 3, "Top, then Child twice");
    assert_eq!(inst[0].document, "Top.SchDoc");
    assert_eq!(inst[0].parent, None);
    assert_eq!(inst[1].document, "Child.SchDoc");
    assert_eq!(inst[1].symbol, "S1");
    assert_eq!(inst[1].path, "S1");
    assert_eq!(inst[1].parent, Some(0));
    assert_eq!(inst[1].suffix, "_A");
    assert_eq!(inst[1].copies, 2);
    assert_eq!(inst[2].symbol, "S2");
    let des: Vec<&str> = inst[2].parts.iter().map(|x| x.designator.as_str()).collect();
    assert_eq!(des, vec!["R1_B", "R2_B"]);
    assert_eq!(inst[2].parts[0].base_designator, "R1");
    assert_eq!(inst[2].parts[0].source_uid, 10);
    assert_ne!(inst[1].parts[0].uid, inst[2].parts[0].uid);
}

#[test]
fn nested_repeats_get_path_suffixes() {
    // Top -> Mid (S1, S2); Mid -> Leaf. Mid and Leaf each have two instances.
    let mut top = sheet(vec![], vec![]);
    top.sheet_symbols = vec![
        sheet_symbol("S1", "Mid.SchDoc", 100.0, 100.0, &[]),
        sheet_symbol("S2", "Mid.SchDoc", 100.0, 300.0, &[]),
    ];
    let mut mid = sheet(vec![], vec![]);
    mid.sheet_symbols = vec![sheet_symbol("M1", "Leaf.SchDoc", 100.0, 100.0, &[])];
    let leaf = sheet(vec![res(5, "R1", 50.0, 0.0)], vec![]);
    let p = project(vec![doc(1, "Top.SchDoc", top), doc(2, "Mid.SchDoc", mid), doc(3, "Leaf.SchDoc", leaf)]);
    let nl = extract(&p, &lib());
    assert_eq!(designators(&nl), vec!["R1_A_A", "R1_B_A"]);
    let inst = hier::instances(&p);
    let paths: Vec<&str> = inst.iter().map(|i| i.path.as_str()).collect();
    assert_eq!(paths, vec!["", "S1", "S1/M1", "S2", "S2/M1"]);
    assert_eq!(inst[2].depth, 2);
    assert_eq!(inst[2].parent, Some(1));
    assert_eq!(inst[4].parent, Some(3));
}

#[test]
fn same_label_on_two_sheets_joins_without_a_warning() {
    // Net labels are global: the same text on two sheets is one net.
    let mk = |r: &str, uid: u64| {
        let mut s = sheet(vec![res(uid, r, 70.0, 0.0)], vec![wire(&[[0.0, 0.0], [50.0, 0.0]])]);
        s.labels = vec![NetLabel {
            locked: false,
            rot: 0,
            pos: [0.0, 0.0],
            text: "NET".into(),
            style: None,
        }];
        s
    };
    let p = project(vec![doc(1, "A.SchDoc", mk("R1", 1)), doc(2, "B.SchDoc", mk("R2", 2))]);
    let nl = extract(&p, &lib());
    assert_eq!(nl.nets.iter().filter(|n| n.name == "NET").count(), 1, "labels join across sheets");
    assert!(!nl.warnings.iter().any(|w| w.0.starts_with(SAME_NAME_WARNING)), "{:?}", nl.warnings);
    let _ = (erc::check(&p, &nl, &ErcSettings::standard()), ErcLevel::Warning);
}

#[test]
fn same_name_through_ports_or_power_does_not_warn() {
    // Flat ports join by name across sheets: that is the intended way to share a net.
    let mk = |r: &str, uid: u64| {
        let mut s = sheet(vec![res(uid, r, 70.0, 0.0)], vec![wire(&[[0.0, 0.0], [50.0, 0.0]])]);
        s.ports = vec![Port {
            locked: false,
            pos: [0.0, 0.0],
            name: "P".into(),
            io: PortIo::default(),
            rot: 0,
            width: 40.0,
            style: None,
        }];
        s
    };
    let nl = extract(&project(vec![doc(1, "A.SchDoc", mk("R1", 1)), doc(2, "B.SchDoc", mk("R2", 2))]), &lib());
    assert_eq!(nl.nets.iter().filter(|n| n.name == "P").count(), 1);
    assert!(nl.warnings.is_empty(), "{:?}", nl.warnings);
}

#[test]
fn cyclic_sheet_symbols_do_not_loop() {
    let mut a = sheet(vec![res(1, "R1", 70.0, 0.0)], vec![]);
    a.sheet_symbols = vec![sheet_symbol("SB", "B.SchDoc", 100.0, 100.0, &[])];
    let mut b = sheet(vec![res(2, "R2", 70.0, 0.0)], vec![]);
    b.sheet_symbols = vec![sheet_symbol("SA", "A.SchDoc", 100.0, 100.0, &[])];
    let nl = extract(&project(vec![doc(1, "A.SchDoc", a), doc(2, "B.SchDoc", b)]), &lib());
    assert_eq!(designators(&nl), vec!["R1", "R2"], "every sheet is still in the netlist once");
    assert!(nl.warnings.iter().any(|w| w.0.contains("above it in the hierarchy")), "{:?}", nl.warnings);
}

#[test]
fn entry_with_nothing_wired_outside_still_gives_each_instance_its_pin_a_net() {
    // Two instances of the child, each with an entry IN that no wire on the top sheet reaches. The
    // child's port IN is the net of each instance; the pin R1 of each instance is on its own net,
    // and the PCB gets one net per instance with that pin (the board's IN net is not shared).
    let p = two_instance_project();
    let nl = extract(&p, &lib());
    assert_eq!(pins_str(&net_named(&nl, "IN_A").pins), vec!["R1_A.1"]);
    assert_eq!(pins_str(&net_named(&nl, "IN_B").pins), vec!["R1_B.1"]);
    let mut pcb = crate::model::Pcb::default();
    let changes = eco::diff(&nl, &pcb);
    eco::apply(&mut pcb, &changes, &nl, &lib());
    let fp = |des: &str| pcb.footprints.iter().find(|f| f.designator == des).unwrap();
    let (r1_s1, r1_s2) = (fp("R1_A"), fp("R1_B"));
    assert_eq!(pcb.pad_net(r1_s1, "1"), pcb.net_by_name("IN_A").unwrap());
    assert_eq!(pcb.pad_net(r1_s2, "1"), pcb.net_by_name("IN_B").unwrap());
    assert_ne!(pcb.net_by_name("IN_A"), pcb.net_by_name("IN_B"));
    // Nothing is left on no net: every IN pad has its instance's net.
    assert!(pcb.pad_net(r1_s1, "1") != NetId::NONE && pcb.pad_net(r1_s2, "1") != NetId::NONE);
}

#[test]
fn entries_joined_by_the_parent_wiring_stay_one_parent_net() {
    // The top sheet wires both entries IN (S1 at y 120, S2 at y 320) to one label on a wire; the two
    // instances share that net, so it keeps the parent's name.
    let mut top = sheet(vec![], vec![wire(&[[100.0, 120.0], [60.0, 120.0], [60.0, 320.0], [100.0, 320.0]])]);
    top.sheet_symbols = vec![
        sheet_symbol("S1", "Child.SchDoc", 100.0, 100.0, &["IN"]),
        sheet_symbol("S2", "Child.SchDoc", 100.0, 300.0, &["IN"]),
    ];
    let p = project(vec![doc(1, "Top.SchDoc", top), doc(2, "Child.SchDoc", child_sheet())]);
    let nl = extract(&p, &lib());
    assert_eq!(pins_str(&net_named(&nl, "IN").pins), vec!["R1_A.1", "R1_B.1"]);
    assert!(nl.net("IN_A").is_none() && nl.net("IN_B").is_none());
}

#[test]
fn eco_gives_each_instance_its_own_footprint() {
    let nl = extract(&two_instance_project(), &lib());
    let mut pcb = crate::model::Pcb::default();
    let changes = eco::diff(&nl, &pcb);
    let msgs = eco::apply(&mut pcb, &changes, &nl, &lib());
    assert_eq!(msgs.len(), changes.len());
    assert_eq!(pcb.footprints.len(), 4, "{msgs:?}");
    let mut des: Vec<&str> = pcb.footprints.iter().map(|f| f.designator.as_str()).collect();
    des.sort();
    assert_eq!(des, vec!["R1_A", "R1_B", "R2_A", "R2_B"]);
    // Pads follow the instance's own local net.
    let f = pcb.footprints.iter().find(|f| f.designator == "R1_B").unwrap();
    assert_eq!(pcb.pad_net(f, "2"), pcb.net_by_name("SIG_B").unwrap());
    // A second diff finds nothing: the footprints are linked by their instance uids.
    assert!(eco::diff(&nl, &pcb).is_empty());

    // Back-annotation skips instance copies (one schematic part cannot take two designators).
    pcb.footprints[0].designator = "X9".into();
    assert!(eco::back_annotate(&nl, &pcb).iter().all(|(uid, _, _)| !hier::is_instance_uid(*uid)));
}

/// The entries of a sheet symbol that take their list from the child's ports (`sheet_links::sync_entries`)
/// join the nets of those ports: the parent's wire on the entry reaches the child's IN net.
#[test]
fn entries_taken_from_the_child_ports_join_the_port_nets() {
    let child = child_sheet();
    let ports: Vec<(String, PortIo)> = child.ports.iter().map(|p| (p.name.clone(), p.io)).collect();
    let mut sym = sheet_symbol("S1", "Child.SchDoc", 100.0, 100.0, &[]);
    assert!(crate::sheet_geom::sheet_links::sync_entries(&mut sym, &ports));
    assert_eq!(sym.entries.len(), 1);
    // The entry sits on the left edge at (100, 110); R9 (pin 2 at (80, 110)) is wired to it.
    let mut top = sheet(vec![res(20, "R9", 60.0, 110.0)], vec![wire(&[[100.0, 110.0], [80.0, 110.0]])]);
    top.sheet_symbols = vec![sym];
    let p = project(vec![doc(1, "Top.SchDoc", top), doc(2, "Child.SchDoc", child)]);
    let nl = extract(&p, &lib());
    let pins = pins_str(&net_named(&nl, "IN").pins);
    assert!(pins.contains(&"R9.2".to_string()), "{pins:?}");
    assert!(pins.contains(&"R1.1".to_string()), "{pins:?}");
}

/// Three component sheets on the top sheet, each linking `Child.SchDoc` (one resistor R1). `orders` are their
/// creation orders (S1, S2, S3); a deleted component sheet is simply left out of `keep`.
fn three_component_sheets(keep: &[(&str, u32)]) -> Project {
    let mut top = sheet(vec![], vec![]);
    top.sheet_symbols = keep
        .iter()
        .enumerate()
        .map(|(k, (des, order))| {
            let mut s = sheet_symbol(des, "Child.SchDoc", 100.0, 100.0 + 200.0 * k as f32, &[]);
            s.link = SheetLink {
                doc: 2,
                order: *order,
                ..Default::default()
            };
            s
        })
        .collect();
    project(vec![
        doc(1, "Top.SchDoc", top),
        doc(2, "Child.SchDoc", sheet(vec![res(10, "R1", 50.0, 0.0)], vec![])),
    ])
}

fn sheet_designators(nl: &Netlist) -> Vec<String> {
    let mut v: Vec<String> = nl.components.iter().map(|c| c.designator.clone()).collect();
    v.sort();
    v
}

#[test]
fn three_component_sheets_take_letters_in_creation_order() {
    let nl = extract(&three_component_sheets(&[("S1", 1), ("S2", 2), ("S3", 3)]), &lib());
    assert_eq!(sheet_designators(&nl), ["R1_A", "R1_B", "R1_C"]);
    // S2 was created first here: its instance is A, and it keeps the uid it has as B above.
    let uid_of = |nl: &Netlist, d: &str| nl.components.iter().find(|c| c.designator == d).unwrap().part_uid;
    let uid_s2 = uid_of(&nl, "R1_B");
    let swapped = extract(&three_component_sheets(&[("S1", 3), ("S2", 1), ("S3", 2)]), &lib());
    assert_eq!(sheet_designators(&swapped), ["R1_A", "R1_B", "R1_C"]);
    assert_eq!(uid_of(&swapped, "R1_A"), uid_s2);
}

#[test]
fn deleting_the_middle_component_sheet_shifts_the_letters_and_keeps_the_uids() {
    let before = three_component_sheets(&[("S1", 1), ("S2", 2), ("S3", 3)]);
    let nl_before = extract(&before, &lib());
    let uid_c = nl_before.components.iter().find(|c| c.designator == "R1_C").unwrap().part_uid;
    let mut pcb = crate::model::Pcb::default();
    let changes = eco::diff(&nl_before, &pcb);
    eco::apply(&mut pcb, &changes, &nl_before, &lib());
    assert_eq!(pcb.footprints.len(), 3);

    // Delete B: the former C becomes B, with the same uid.
    let after = three_component_sheets(&[("S1", 1), ("S3", 3)]);
    let nl_after = extract(&after, &lib());
    assert_eq!(sheet_designators(&nl_after), ["R1_A", "R1_B"]);
    assert_eq!(nl_after.components.iter().find(|c| c.designator == "R1_B").unwrap().part_uid, uid_c);

    // The board follows through the ECO: the former C is renamed, nothing is added for it.
    let changes = eco::diff(&nl_after, &pcb);
    let renames: Vec<_> = changes
        .iter()
        .filter(|c| matches!(c, eco::EcoChange::ChangeDesignator { from, to } if from == "R1_C" && to == "R1_B"))
        .collect();
    assert_eq!(renames.len(), 1, "{changes:?}");
    assert!(!changes
        .iter()
        .any(|c| matches!(c, eco::EcoChange::AddComponent { designator, .. } if designator == "R1_B")));
    let removed: Vec<_> = changes.iter().filter(|c| matches!(c, eco::EcoChange::RemoveComponent { .. })).collect();
    assert_eq!(removed.len(), 1, "only the deleted sheet's footprint goes: {changes:?}");
}

#[test]
fn a_missing_component_sheet_is_left_out_of_the_netlist() {
    let mut p = three_component_sheets(&[("S1", 1)]);
    if let DocKind::Sheet(s) = &mut p.docs[0].kind {
        s.sheet_symbols[0].child = "Gone.SchDoc".into();
        s.sheet_symbols[0].link = SheetLink {
            doc: 99,
            order: 1,
            missing: true,
            ..Default::default()
        };
    }
    let nl = extract(&p, &lib());
    // The child sheet stands alone as a root (one instance, no suffix); the disabled block adds nothing.
    assert_eq!(designators(&nl), vec!["R1"]);
    let tree = hier::build(&hier::sheets_of(&p));
    assert!(tree.warnings.is_empty(), "{:?}", tree.warnings);
}

/// Three component sheets linking the child of `child_sheet()` (R1, R2, local label SIG, port IN) plus an
/// off-sheet connector VCC (a global name). `keep` lists the component sheets still on the top sheet.
fn three_instances_with_globals(keep: &[(&str, u32)]) -> Project {
    let mut child = child_sheet();
    child.off_sheets.push(OffSheet {
        locked: false,
        pos: [300.0, 60.0],
        name: "VCC".into(),
        rot: 0,
        style: None,
    });
    let mut top = sheet(vec![], vec![]);
    top.sheet_symbols = keep
        .iter()
        .enumerate()
        .map(|(k, (des, order))| {
            let mut s = sheet_symbol(des, "Child.SchDoc", 100.0, 100.0 + 200.0 * k as f32, &[]);
            s.link = SheetLink {
                doc: 2,
                order: *order,
                ..Default::default()
            };
            s
        })
        .collect();
    project(vec![doc(1, "Top.SchDoc", top), doc(2, "Child.SchDoc", child)])
}

#[test]
fn global_names_stay_unsuffixed_across_repeated_instances() {
    let nl = extract(&three_instances_with_globals(&[("S1", 1), ("S2", 2), ("S3", 3)]), &lib());
    for letter in ["A", "B", "C"] {
        assert!(nl.net(&format!("SIG_{letter}")).is_some(), "local SIG_{letter} missing");
        assert!(nl.net(&format!("VCC_{letter}")).is_none(), "global VCC was suffixed");
    }
    assert!(nl.net("VCC").is_some(), "global VCC must keep its name");
}

#[test]
fn deleting_instance_b_renames_the_local_nets_of_former_c_through_eco() {
    let before = extract(&three_instances_with_globals(&[("S1", 1), ("S2", 2), ("S3", 3)]), &lib());
    let mut pcb = crate::model::Pcb::default();
    let first = eco::diff(&before, &pcb);
    eco::apply(&mut pcb, &first, &before, &lib());
    assert!(eco::diff(&before, &pcb).is_empty());
    // A routed track of former C on its local net SIG_C.
    let sig_c = pcb.net_by_name("SIG_C").unwrap();
    let track = crate::model::Track {
        locked: false,
        layer: Layer::Top,
        width: crate::units::Nm::from_mm(0.2),
        points: vec![
            [crate::units::Nm::from_mm(1.0), crate::units::Nm::from_mm(1.0)],
            [crate::units::Nm::from_mm(2.0), crate::units::Nm::from_mm(1.0)],
        ],
        net: sig_c,
    };
    pcb.tracks.push(track);

    let after = extract(&three_instances_with_globals(&[("S1", 1), ("S3", 3)]), &lib());
    let changes = eco::diff(&after, &pcb);

    // Former B's SIG_B is doomed (its pads sit on the footprints this ECO removes): it goes first, and former C's
    // SIG_C is renamed to it, so the copper keeps its net.
    let pos = |pred: &dyn Fn(&eco::EcoChange) -> bool| changes.iter().position(|c| pred(c));
    let rm_b = pos(&|c| matches!(c, eco::EcoChange::RemoveNet { name } if name == "SIG_B")).expect("SIG_B removed");
    let ren = pos(&|c| matches!(c, eco::EcoChange::RenameNet { from, to } if from == "SIG_C" && to == "SIG_B")).expect("SIG_C renamed");
    assert!(rm_b < ren, "{changes:?}");
    assert!(
        !changes
            .iter()
            .any(|c| matches!(c, eco::EcoChange::ConnectPad { designator, net, .. } if designator == "R1_B" && net == "SIG_B")),
        "{changes:?}"
    );
    assert!(
        !changes.iter().any(|c| matches!(c, eco::EcoChange::AddNet { name } if name == "SIG_B")),
        "{changes:?}"
    );
    // Applying the changes moves the track of former C onto SIG_B, and keeps it.
    let before_tracks = pcb.tracks.len();
    eco::apply(&mut pcb, &changes, &after, &lib());
    assert_eq!(pcb.tracks.len(), before_tracks);
    let id = pcb.net_by_name("SIG_B").expect("SIG_B exists after the ECO");
    assert_eq!(pcb.tracks.last().unwrap().net, id);
    assert!(pcb.net_by_name("SIG_C").is_none());
    assert!(eco::diff(&after, &pcb).is_empty(), "{:?}", eco::diff(&after, &pcb));
    // Former C's parts are renamed, nothing is added.
    assert!(!changes.iter().any(|c| matches!(c, eco::EcoChange::AddComponent { .. })), "{changes:?}");
    // Only the deleted instance's own parts go.
    let removed: Vec<&str> = changes
        .iter()
        .filter_map(|c| match c {
            eco::EcoChange::RemoveComponent { designator } => Some(designator.as_str()),
            _ => None,
        })
        .collect();
    assert!(removed.iter().all(|d| d.ends_with("_B")) && removed.len() == 2, "{removed:?}");
    // The global net is not touched.
    assert!(
        !changes
            .iter()
            .any(|c| matches!(c, eco::EcoChange::RemoveNet { name } | eco::EcoChange::AddNet { name } if name == "VCC")),
        "{changes:?}"
    );
}
