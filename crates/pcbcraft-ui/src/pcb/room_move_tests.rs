//! Tests of the room moves on the board: moving a room with its members and local copper, the lock
//! refusal, resizing by the handles, and Copy Room Format. The board is the two-instance sheet project
//! with its rooms (`netlist::room_tests::board_with_rooms`).

use crate::model::{Layer, Pcb, Track};
use crate::netlist::room_tests::{board_with_rooms, child_instance_suffixes};
use crate::pcb::room_move;
use crate::project::channels::CopyRoomOptions;
use crate::units::{Nm, Pt};

fn nm(mm: f64) -> Nm {
    Nm((mm * 1e6).round() as i64)
}

fn at(x: f64, y: f64) -> Pt {
    [nm(x), nm(y)]
}

fn fp_index(pcb: &Pcb, des: &str) -> usize {
    pcb.footprints.iter().position(|f| f.designator == des).unwrap()
}

fn room_index(pcb: &Pcb, name: &str) -> usize {
    pcb.rooms.iter().position(|r| r.name == name).unwrap()
}

/// Puts the members of instance `s` at fixed spots (R1 at `origin`, R2 ten mm right of it) and makes the
/// room's outline a box around them. Returns the room index.
fn place_instance(pcb: &mut Pcb, s: &str, origin: (f64, f64)) -> usize {
    let (ox, oy) = origin;
    let r1 = fp_index(pcb, &format!("R1{s}"));
    let r2 = fp_index(pcb, &format!("R2{s}"));
    pcb.footprints[r1].pos = at(ox, oy);
    pcb.footprints[r2].pos = at(ox + 10.0, oy);
    let ri = room_index(pcb, &format!("Child{s}"));
    pcb.rooms[ri].outline = vec![at(ox - 5.0, oy - 5.0), at(ox + 15.0, oy - 5.0), at(ox + 15.0, oy + 5.0), at(ox - 5.0, oy + 5.0)];
    ri
}

fn track(points: Vec<Pt>, net: crate::model::NetId) -> Track {
    Track {
        locked: false,
        layer: Layer::Top,
        width: nm(0.2),
        points,
        net,
    }
}

#[test]
fn moving_a_room_moves_members_and_their_local_copper_only() {
    let (mut pcb, _) = board_with_rooms();
    let s1 = child_instance_suffixes()[0].clone();
    let ri = place_instance(&mut pcb, &s1, (20.0, 20.0));
    let r1 = fp_index(&pcb, &format!("R1{s1}"));
    let r2 = fp_index(&pcb, &format!("R2{s1}"));
    // R1 pad 2 and R2 pad 1 share the signal net; R1 pad 1 is on the input net, which nothing outside uses.
    let sig = pcb.pad_net(&pcb.footprints[r1], "2");
    let inn = pcb.pad_net(&pcb.footprints[r1], "1");
    assert!(!sig.is_none() && !inn.is_none());
    // Local copper: a track on the signal net between the members, and one on the input net that leaves the room.
    pcb.tracks.push(track(vec![at(20.0, 20.0), at(30.0, 20.0)], sig));
    pcb.tracks.push(track(vec![at(20.0, 20.0), at(100.0, 100.0)], inn));
    let r2_before = pcb.footprints[r2].pos;
    assert!(room_move::move_room(&mut pcb, ri, at(5.0, 0.0)));
    assert_eq!(pcb.footprints[r1].pos, at(25.0, 20.0));
    assert_eq!(pcb.footprints[r2].pos, [r2_before[0] + nm(5.0), r2_before[1]]);
    assert_eq!(pcb.tracks[0].points, vec![at(25.0, 20.0), at(35.0, 20.0)], "the local track moves");
    assert_eq!(
        pcb.tracks[1].points,
        vec![at(20.0, 20.0), at(100.0, 100.0)],
        "a track that leaves the room stays"
    );
    assert_eq!(
        pcb.rooms[ri].outline[0],
        at(20.0, 15.0),
        "the outline moves with the members (it began at 15 mm)"
    );
}

#[test]
fn a_locked_member_blocks_the_room_move_with_a_message() {
    let (mut pcb, _) = board_with_rooms();
    let s1 = child_instance_suffixes()[0].clone();
    let ri = place_instance(&mut pcb, &s1, (20.0, 20.0));
    let r2 = fp_index(&pcb, &format!("R2{s1}"));
    pcb.footprints[r2].locked = true;
    let msg = room_move::blocked(&pcb, ri).expect("blocked");
    assert!(msg.starts_with("Cannot move room Child") && msg.contains(&format!("R2{s1} is locked")), "{msg}");
    let r1 = fp_index(&pcb, &format!("R1{s1}"));
    let before = pcb.footprints[r1].pos;
    assert!(!room_move::move_room(&mut pcb, ri, at(5.0, 0.0)));
    assert_eq!(pcb.footprints[r1].pos, before);
}

#[test]
fn resizing_a_room_changes_only_its_outline() {
    let (mut pcb, _) = board_with_rooms();
    let s1 = child_instance_suffixes()[0].clone();
    let ri = place_instance(&mut pcb, &s1, (20.0, 20.0));
    let members: Vec<(usize, Pt)> = room_move::member_indices(&pcb, ri).into_iter().map(|k| (k, pcb.footprints[k].pos)).collect();
    // Handle 3 is the right edge middle: dragging it out to x = 40 widens the room only.
    assert!(room_move::resize_to(&mut pcb, ri, 3, at(40.0, 20.0)));
    assert_eq!(pcb.rooms[ri].outline[1], at(40.0, 15.0));
    assert_eq!(pcb.rooms[ri].outline[2], at(40.0, 25.0));
    for (k, p) in members {
        assert_eq!(pcb.footprints[k].pos, p, "a resize leaves the members in place");
    }
}

#[test]
fn copy_room_format_places_the_target_members_at_the_same_relative_spots() {
    let (mut pcb, _) = board_with_rooms();
    let suffixes = child_instance_suffixes();
    let (s1, s2) = (suffixes[0].clone(), suffixes[1].clone());
    place_instance(&mut pcb, &s1, (20.0, 20.0));
    place_instance(&mut pcb, &s2, (60.0, 70.0));
    let reports = room_move::copy_room_format(&mut pcb, &format!("Child{s1}"), &[format!("Child{s2}")], &CopyRoomOptions::default()).expect("copied");
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].footprints, 2, "{reports:?}");
    let r1 = pcb.footprints[fp_index(&pcb, &format!("R1{s2}"))].pos;
    let r2 = pcb.footprints[fp_index(&pcb, &format!("R2{s2}"))].pos;
    // The source has R2 ten mm to the right of R1; so has the target, wherever it sat before.
    assert_eq!(r2[0].0 - r1[0].0, nm(10.0).0);
    assert_eq!(r2[1], r1[1]);
    // The target room moved with its parts: its outline still encloses R1.
    let xs: Vec<i64> = pcb.rooms[room_index(&pcb, &format!("Child{s2}"))].outline.iter().map(|p| p[0].0).collect();
    assert!(*xs.iter().min().unwrap() <= r1[0].0 && r1[0].0 <= *xs.iter().max().unwrap());
    // A room that does not exist is refused.
    assert!(room_move::copy_room_format(&mut pcb, "Nope", &[format!("Child{s2}")], &CopyRoomOptions::default()).is_err());
}
