//! Tests of the sheet rooms (Class Generation, Generate Rooms): one room per instance of a checked sheet,
//! made and removed by Update PCB (`eco::diff` / `eco::apply`).

use crate::library::Library;
use crate::model::*;
use crate::netlist::hier;
use crate::netlist::{eco, extract};
#[cfg(test)]
use crate::units::Nm;
use std::path::PathBuf;

fn lib() -> Library {
    Library::open(PathBuf::from("/nonexistent-pcbcraft-room-test"), false)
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

fn sheet_symbol(des: &str, child: &str, x: f32, y: f32) -> SheetSymbol {
    SheetSymbol {
        locked: false,
        pos: [x, y],
        size: [60.0, 40.0],
        designator: des.into(),
        child: child.into(),
        entries: vec![SheetEntry {
            name: "IN".into(),
            side: EntrySide::Left,
            offset: 20.0,
            io: PortIo::default(),
            len: None,
        }],
        colours: Default::default(),
        link: Default::default(),
    }
}

/// The repeated child: R1 (uid 10) and R2 (uid 11), no wiring to the outside.
fn child_sheet() -> Sheet {
    sheet(
        vec![part(10, "Resistor", "R1", 50.0, 0.0), part(11, "Resistor", "R2", 150.0, 0.0)],
        vec![wire(&[[0.0, 0.0], [30.0, 0.0]]), wire(&[[70.0, 0.0], [130.0, 0.0]])],
    )
}

/// Top sheet with two sheet symbols placing `Child.SchDoc`, so the child has two instances.
fn two_instance_project() -> Project {
    let mut top = sheet(vec![], vec![]);
    top.sheet_symbols = vec![
        sheet_symbol("S1", "Child.SchDoc", 100.0, 100.0),
        sheet_symbol("S2", "Child.SchDoc", 100.0, 300.0),
    ];
    Project {
        docs: vec![doc(1, "Top.SchDoc", top), doc(2, "Child.SchDoc", child_sheet())],
        ..Project::new("Test.PrjPcb".into())
    }
}

/// The instance suffixes of the child, in hierarchy order (the naming scheme is the hierarchy's).
fn child_suffixes(p: &Project) -> Vec<String> {
    hier::instances(p)
        .into_iter()
        .filter(|i| i.document == "Child.SchDoc")
        .map(|i| i.suffix)
        .collect()
}

fn with_rooms(mut p: Project, sheet: &str, on: bool) -> Project {
    p.options.class_gen.sheet_mut(sheet).rooms = on;
    p
}

fn room_names(pcb: &Pcb) -> Vec<String> {
    let mut v: Vec<String> = pcb.rooms.iter().filter(|r| !r.sheet.is_empty()).map(|r| r.name.clone()).collect();
    v.sort();
    v
}

#[test]
fn eco_makes_one_room_per_instance_with_its_own_members() {
    let p = with_rooms(two_instance_project(), "Child.SchDoc", true);
    let nl = extract(&p, &lib());
    assert_eq!(nl.rooms.len(), 2, "{:?}", nl.rooms);
    let mut pcb = Pcb::default();
    let changes = eco::diff(&nl, &pcb);
    let msgs = eco::apply(&mut pcb, &changes, &nl, &lib());
    assert!(msgs.iter().any(|m| m.starts_with("Added room")), "{msgs:?}");
    // The app gives the new footprints their uids, then syncs the rooms' members (see `sync_room_members`).
    let mut next = 100;
    for f in pcb.footprints.iter_mut().filter(|f| f.uid == 0) {
        f.uid = next;
        next += 1;
    }
    eco::sync_room_members(&mut pcb, &nl);

    let suffixes = child_suffixes(&p);
    assert_eq!(suffixes.len(), 2);
    let mut want_names: Vec<String> = suffixes.iter().map(|s| format!("Child{s}")).collect();
    want_names.sort();
    assert_eq!(room_names(&pcb), want_names);

    for s in &suffixes {
        let room = pcb.rooms.iter().find(|r| r.name == format!("Child{s}")).unwrap();
        assert_eq!(room.sheet, "Child.SchDoc");
        let mut des: Vec<String> = room
            .components
            .iter()
            .map(|uid| pcb.footprints.iter().find(|f| f.uid == *uid).unwrap().designator.clone())
            .collect();
        des.sort();
        assert_eq!(des, vec![format!("R1{s}"), format!("R2{s}")]);
        // The room encloses its members (their boxes are inside the outline).
        let xs: Vec<i64> = room.outline.iter().map(|p| p[0].0).collect();
        let ys: Vec<i64> = room.outline.iter().map(|p| p[1].0).collect();
        for uid in &room.components {
            let f = pcb.footprints.iter().find(|f| f.uid == *uid).unwrap();
            let x = f.pos[0].0;
            let y = f.pos[1].0;
            assert!(x > *xs.iter().min().unwrap() && x < *xs.iter().max().unwrap());
            assert!(y > *ys.iter().min().unwrap() && y < *ys.iter().max().unwrap());
        }
    }
    // A second diff finds nothing: rooms and members agree with the netlist.
    assert!(eco::diff(&nl, &pcb).is_empty(), "{:?}", eco::diff(&nl, &pcb));
}

#[test]
fn unchecking_the_sheet_removes_its_rooms() {
    let on = with_rooms(two_instance_project(), "Child.SchDoc", true);
    let nl_on = extract(&on, &lib());
    let mut pcb = Pcb::default();
    let changes = eco::diff(&nl_on, &pcb);
    eco::apply(&mut pcb, &changes, &nl_on, &lib());
    assert_eq!(room_names(&pcb).len(), 2);

    let off = with_rooms(two_instance_project(), "Child.SchDoc", false);
    let nl_off = extract(&off, &lib());
    let changes = eco::diff(&nl_off, &pcb);
    let removes = changes.iter().filter(|c| matches!(c, eco::EcoChange::RemoveRoom { .. })).count();
    assert_eq!(removes, 2, "{changes:?}");
    let msgs = eco::apply(&mut pcb, &changes, &nl_off, &lib());
    assert_eq!(msgs.iter().filter(|m| m.starts_with("Removed room")).count(), 2, "{msgs:?}");
    assert!(room_names(&pcb).is_empty());
    // The parts stay on the board: only the rooms go.
    assert_eq!(pcb.footprints.len(), 4);
}

/// The board of the two-instance project with its sheet rooms made the way the app makes them (Update PCB,
/// uids, member sync). Returns the board and the names of its sheet rooms.
pub fn board_with_rooms() -> (Pcb, Vec<String>) {
    let p = with_rooms(two_instance_project(), "Child.SchDoc", true);
    let nl = extract(&p, &lib());
    let mut pcb = Pcb::default();
    let changes = eco::diff(&nl, &pcb);
    eco::apply(&mut pcb, &changes, &nl, &lib());
    let mut next = 100;
    for f in pcb.footprints.iter_mut().filter(|f| f.uid == 0) {
        f.uid = next;
        next += 1;
    }
    eco::sync_room_members(&mut pcb, &nl);
    let names = room_names(&pcb);
    (pcb, names)
}

/// Suffixes of the two instances of the child sheet, in hierarchy order.
pub fn child_instance_suffixes() -> Vec<String> {
    child_suffixes(&with_rooms(two_instance_project(), "Child.SchDoc", true))
}

#[test]
fn hand_drawn_rooms_are_not_touched_by_update_pcb() {
    let mut pcb = Pcb::default();
    pcb.rooms.push(Room {
        locked: false,
        name: "Room1".into(),
        bottom: false,
        outline: vec![[Nm(0), Nm(0)], [Nm(5_000_000), Nm(0)], [Nm(5_000_000), Nm(5_000_000)], [Nm(0), Nm(5_000_000)]],
        components: vec![],
        sheet: String::new(),
    });
    let nl = extract(&with_rooms(two_instance_project(), "Child.SchDoc", false), &lib());
    let changes = eco::diff(&nl, &pcb);
    assert!(!changes.iter().any(|c| matches!(c, eco::EcoChange::RemoveRoom { .. })));
    eco::apply(&mut pcb, &changes, &nl, &lib());
    assert!(pcb.rooms.iter().any(|r| r.name == "Room1"));
}
