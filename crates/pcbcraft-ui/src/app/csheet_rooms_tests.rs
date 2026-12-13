//! The component sheet fixture end to end: Update PCB makes the rooms of a repeated sheet, Copy
//! Room Format copies instance A onto B, and room B is moved by +10 mm X. Checked on the in-memory project.
use super::*;
use crate::model::{Footprint, Pcb, Room, Track};
use crate::pcb::pads_world;
use crate::units::Pt;

fn board(ws: &Workspace) -> &Pcb {
    for d in ws.projects.iter().flat_map(|p| p.docs.iter()) {
        if let (DocKind::Pcb(b), "CSheetDemo.PcbDoc") = (&d.kind, d.name.as_str()) {
            return b;
        }
    }
    panic!("no CSheetDemo.PcbDoc");
}

fn fp<'a>(b: &'a Pcb, des: &str) -> &'a Footprint {
    b.footprints
        .iter()
        .find(|f| f.designator == des)
        .unwrap_or_else(|| panic!("no footprint {des}"))
}

fn room<'a>(b: &'a Pcb, name: &str) -> &'a Room {
    b.rooms.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no room {name}"))
}

/// Whether a pad of `f` sits at the board point `p` (nm, 10 um tolerance).
fn on_pad(b: &Pcb, f: &Footprint, p: &Pt) -> bool {
    pads_world(b, f)
        .iter()
        .any(|w| ((w.x as f64) * 1e6 - p[0].0 as f64).abs() < 10_000.0 && ((w.y as f64) * 1e6 - p[1].0 as f64).abs() < 10_000.0)
}

/// The first two-point track with one end on a pad of `a` and the other on a pad of `c`.
fn track_between(b: &Pcb, a: &Footprint, c: &Footprint) -> Option<Track> {
    b.tracks
        .iter()
        .find(|t| {
            t.points.len() == 2 && ((on_pad(b, a, &t.points[0]) && on_pad(b, c, &t.points[1])) || (on_pad(b, c, &t.points[0]) && on_pad(b, a, &t.points[1])))
        })
        .cloned()
}

/// Footprint position in mm.
fn pos_mm(f: &Footprint) -> [f64; 2] {
    [f.pos[0].0 as f64 / 1e6, f.pos[1].0 as f64 / 1e6]
}

/// The member footprints of a room, by designator.
fn members(b: &Pcb, name: &str) -> Vec<String> {
    let mut v: Vec<String> = room(b, name)
        .components
        .iter()
        .filter_map(|u| b.footprints.iter().find(|f| f.uid == *u))
        .map(|f| f.designator.clone())
        .collect();
    v.sort();
    v
}

#[test]
fn eco_rooms_copy_a_to_b_then_move_b() {
    let mut ws = start_page::empty_workspace();
    demo_component_sheets(&mut ws);

    // Update PCB made one room per instance, named with the instance letter, holding that instance's parts.
    let names: Vec<String> = board(&ws).rooms.iter().map(|r| r.name.clone()).collect();
    assert_eq!(names, ["Temperature Sensor_A", "Temperature Sensor_B"]);
    assert_eq!(members(board(&ws), "Temperature Sensor_A"), ["C1_A", "R1_A"]);
    assert_eq!(members(board(&ws), "Temperature Sensor_B"), ["C1_B", "R1_B"]);

    // Instance A is laid out as the demo sets it, with a track on the net R1_A and C1_A share.
    let ra = pos_mm(fp(board(&ws), "R1_A"));
    let ca = pos_mm(fp(board(&ws), "C1_A"));
    assert_eq!(ra, [12.0, 14.0]);
    assert_eq!(ca, [22.0, 14.0]);
    let net_a = track_between(board(&ws), fp(board(&ws), "R1_A"), fp(board(&ws), "C1_A"))
        .expect("track on A")
        .net;
    assert!(!net_a.is_none());

    // Before the copy, the only track is A's.
    assert_eq!(board(&ws).tracks.len(), 1, "{:?}", board(&ws).tracks);

    // Copy Room Format A -> B: B's parts sit at the same offsets as A's, and B's room takes A's shape over them.
    demo_csheet_room_ops(&mut ws, true, false);
    let rb = pos_mm(fp(board(&ws), "R1_B"));
    let cb = pos_mm(fp(board(&ws), "C1_B"));
    assert_eq!([cb[0] - rb[0], cb[1] - rb[1]], [ca[0] - ra[0], ca[1] - ra[1]], "same relative positions on B");
    let net_b = fp(board(&ws), "R1_B")
        .pad_nets
        .iter()
        .map(|(_, n)| *n)
        .find(|n| !n.is_none())
        .expect("R1_B has a net");
    assert_ne!(net_b, net_a, "B's local net is its own");
    let tb = track_between(board(&ws), fp(board(&ws), "R1_B"), fp(board(&ws), "C1_B")).expect("track copied to B");
    assert_eq!(tb.net, net_b, "the copied track is on B's local net");
    let (oa, ob) = (
        room(board(&ws), "Temperature Sensor_A").outline.clone(),
        room(board(&ws), "Temperature Sensor_B").outline.clone(),
    );
    let shift = [((rb[0] - ra[0]) * 1e6).round() as i64, ((rb[1] - ra[1]) * 1e6).round() as i64];
    for (p, q) in oa.iter().zip(ob.iter()) {
        assert_eq!(q[0].0 - p[0].0, shift[0]);
        assert_eq!(q[1].0 - p[1].0, shift[1]);
    }
    // Every part of B lies inside B's room.
    for des in ["R1_B", "C1_B"] {
        let p = pos_mm(fp(board(&ws), des));
        let (x0, x1) = (
            ob.iter().map(|q| q[0].0).min().unwrap() as f64 / 1e6,
            ob.iter().map(|q| q[0].0).max().unwrap() as f64 / 1e6,
        );
        let (y0, y1) = (
            ob.iter().map(|q| q[1].0).min().unwrap() as f64 / 1e6,
            ob.iter().map(|q| q[1].0).max().unwrap() as f64 / 1e6,
        );
        assert!(p[0] > x0 && p[0] < x1 && p[1] > y0 && p[1] < y1, "{des} at {p:?} outside B's room");
    }

    // Move room B by +10 mm in X: its parts, its room and the track on its local net move with it.
    let before_b = pos_mm(fp(board(&ws), "R1_B"));
    let before_room_x = room(board(&ws), "Temperature Sensor_B").outline[0][0].0;
    let before_track = tb.points.clone();
    demo_csheet_room_ops(&mut ws, false, true);
    assert_eq!(pos_mm(fp(board(&ws), "R1_B")), [before_b[0] + 10.0, before_b[1]]);
    assert_eq!(pos_mm(fp(board(&ws), "C1_B"))[0], cb[0] + 10.0);
    assert_eq!(room(board(&ws), "Temperature Sensor_B").outline[0][0].0, before_room_x + 10_000_000);
    let moved = track_between(board(&ws), fp(board(&ws), "R1_B"), fp(board(&ws), "C1_B")).expect("track still on B");
    for (p, q) in before_track.iter().zip(moved.points.iter()) {
        assert_eq!(q[0].0, p[0].0 + 10_000_000);
        assert_eq!(q[1].0, p[1].0);
    }
    // A stays where it was.
    assert_eq!(pos_mm(fp(board(&ws), "R1_A")), ra);
}
