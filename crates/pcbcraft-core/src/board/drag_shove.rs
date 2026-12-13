//! Interactive drag with shove: moving a track segment or a via by a drag gesture, under
//! the router mode.
//!
//! - `Ignore`: the move is applied as it is; the clearance check is skipped (DRC reports the result).
//! - `Walkaround` / `Hug`: the move stops at the last position that creates no new clearance violation.
//! - `Push`: other nets' tracks and vias in the way are shoved aside with `route::shove::shove_insert`;
//!   the move stops at the last position where the shove succeeds and the clearance does not get worse.
//!
//! A segment drag moves the segment and slides its neighbours (`edit_tracks::drag_segment`). A via drag
//! moves the via, and the tracks that end on it follow, re-angled with a 45-degree corner. Both are
//! one board edit: the functions return the new board and the caller stores it as one undo step.
//! Footprints are not pushed; dragging one is not handled here (gap).

use crate::board::edit_tracks;
use crate::drc::{self, DrcOptions};
use crate::model::{Pcb, Track, Via};
use crate::route::shove::shove_insert;
use crate::route::RouterMode;
use crate::units::{Nm, Pt};

/// Bisection steps used to find the last legal position of a blocked drag (about 1/65 536 of the move).
const STEPS: u32 = 16;

/// Outcome of one drag gesture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DragReport {
    /// The move that was applied, in mm (less than `requested` when the drag stopped).
    pub applied: [f64; 2],
    /// The move that was asked for, in mm.
    pub requested: [f64; 2],
    pub stopped: bool,
    /// Why the drag stopped: the blocking object from the shove or the clearance check.
    pub reason: Option<String>,
    /// Indices of the tracks changed: the dragged ones and the ones pushed aside.
    pub tracks: Vec<usize>,
    /// Indices of the vias changed: the dragged one and the ones pushed aside.
    pub vias: Vec<usize>,
}

/// Replacement objects at their indices, sorted by index. Moves the dragged objects; the rest is untouched.
#[derive(Clone, Debug, Default)]
struct Move {
    tracks: Vec<(usize, Track)>,
    vias: Vec<(usize, Via)>,
}

/// A candidate board after a move that passed the router mode: the whole board, and every index changed.
struct Done {
    pcb: Pcb,
    tracks: Vec<usize>,
    vias: Vec<usize>,
}

/// Drags segment `seg` of track `track` by `delta` under `mode`. Edits `pcb` in place (the caller
/// makes the undo snapshot). Err only when the indices are wrong or an Ignore-mode move has no 45-degree joint.
pub fn drag_segment_shove(pcb: &mut Pcb, track: usize, seg: usize, delta: Pt, mode: RouterMode) -> Result<DragReport, String> {
    let n = pcb.tracks.get(track).map(|t| t.points.len()).ok_or_else(|| format!("No track {track}"))?;
    if seg + 1 >= n {
        return Err(format!("Track {track} has no segment {seg}"));
    }
    let (new, rep) = {
        let base: &Pcb = pcb;
        drag(base, delta, mode, &|d| segment_move(base, track, seg, d))?
    };
    if let Some(np) = new {
        *pcb = np;
    }
    Ok(rep)
}

/// Drags via `via` by `delta` under `mode`; the tracks that end on it follow with 45-degree corners.
/// Edits `pcb` in place, like `drag_segment_shove`.
pub fn drag_via_shove(pcb: &mut Pcb, via: usize, delta: Pt, mode: RouterMode) -> Result<DragReport, String> {
    if pcb.vias.get(via).is_none() {
        return Err(format!("No via {via}"));
    }
    let (new, rep) = {
        let base: &Pcb = pcb;
        drag(base, delta, mode, &|d| via_move(base, via, d))?
    };
    if let Some(np) = new {
        *pcb = np;
    }
    Ok(rep)
}

fn mm2(d: Pt) -> [f64; 2] {
    [d[0].mm64(), d[1].mm64()]
}

/// `d` scaled by `t` (rounded to whole nanometres).
fn scale_pt(d: Pt, t: f64) -> Pt {
    [Nm((d[0].0 as f64 * t).round() as i64), Nm((d[1].0 as f64 * t).round() as i64)]
}

/// Number of clearance and short-circuit violations on the board. Copper of two nets that overlap is a
/// short, not a clearance gap, so both are counted.
fn clearance_count(pcb: &Pcb) -> usize {
    drc::run(
        pcb,
        &DrcOptions {
            only: vec!["Clearance".into(), "ShortCircuit".into()],
            max: 0,
        },
    )
    .len()
}

/// The move of one segment of a track by `d` (the neighbours slide, see `edit_tracks::drag_segment`).
fn segment_move(pcb: &Pcb, track: usize, seg: usize, d: Pt) -> Result<Move, String> {
    let t = pcb.tracks.get(track).ok_or_else(|| format!("No track {track}"))?;
    // The geometry is computed on a board holding just this track.
    let mut one = Pcb::default();
    one.tracks.push(t.clone());
    if !edit_tracks::drag_segment(&mut one, 0, seg, d) {
        return Err(format!("Cannot move segment {seg} of track {track} there (no 45-degree joint fits)"));
    }
    let moved = one.tracks.pop().ok_or("internal: the track vanished")?;
    Ok(Move {
        tracks: vec![(track, moved)],
        vias: vec![],
    })
}

/// Replaces the end `to` of the polyline `pts` by a 45-degree corner: the leg from the previous point
/// is axis-aligned and the leg into `to` is diagonal (or the other way round when the end is not on a
/// 45-degree line). The corner is omitted when it would coincide with the previous point or with `to`.
fn reangle_end(pts: &mut Vec<Pt>, to: Pt) -> Result<(), String> {
    if pts.len() < 2 {
        return Err("a track needs two points".into());
    }
    pts.pop();
    let a = *pts.last().ok_or("internal: no previous point")?;
    let (dx, dy) = (to[0].0 - a[0].0, to[1].0 - a[1].0);
    let k = dx.abs().min(dy.abs());
    let corner = [Nm(to[0].0 - dx.signum() * k), Nm(to[1].0 - dy.signum() * k)];
    if corner != a && corner != to {
        pts.push(corner);
    }
    pts.push(to);
    Ok(())
}

/// The move of a via by `d`: the via, and the tracks of its net that end on it, re-angled to the new spot.
fn via_move(pcb: &Pcb, via: usize, d: Pt) -> Result<Move, String> {
    let v = pcb.vias.get(via).ok_or_else(|| format!("No via {via}"))?;
    let old = v.pos;
    let new = [Nm(old[0].0 + d[0].0), Nm(old[1].0 + d[1].0)];
    let mut tracks = vec![];
    for (i, t) in pcb.tracks.iter().enumerate() {
        if t.net != v.net || t.points.len() < 2 {
            continue;
        }
        let first = t.points[0] == old;
        let last = t.points[t.points.len() - 1] == old;
        if !first && !last {
            continue;
        }
        let mut pts = t.points.clone();
        if last {
            reangle_end(&mut pts, new)?;
        }
        if first {
            pts.reverse();
            reangle_end(&mut pts, new)?;
            pts.reverse();
        }
        pts.dedup();
        if pts.len() < 2 {
            return Err(format!(
                "The track of net {} would collapse at the via",
                pcb.net(t.net).map_or("?", |n| n.name.as_str())
            ));
        }
        tracks.push((i, Track { points: pts, ..t.clone() }));
    }
    Ok(Move {
        tracks,
        vias: vec![(via, Via { pos: new, ..v.clone() })],
    })
}

/// Writes a move into a board (replacing the objects at their indices).
fn apply(pcb: &mut Pcb, mv: &Move) {
    for (i, t) in &mv.tracks {
        pcb.tracks[*i] = t.clone();
    }
    for (i, v) in &mv.vias {
        pcb.vias[*i] = v.clone();
    }
}

/// Applies a move under `mode`. `Ok` when the resulting board is legal for the mode.
/// `baseline` is the clearance violation count before the drag (ignored in Ignore mode).
fn attempt(pcb: &Pcb, mv: &Move, mode: RouterMode, baseline: usize) -> Result<Done, String> {
    let dragged_t: Vec<usize> = mv.tracks.iter().map(|(i, _)| *i).collect();
    let dragged_v: Vec<usize> = mv.vias.iter().map(|(i, _)| *i).collect();
    match mode {
        RouterMode::Push => shove_move(pcb, mv, baseline),
        _ => {
            let mut out = pcb.clone();
            apply(&mut out, mv);
            if mode != RouterMode::Ignore && clearance_count(&out) > baseline {
                return Err("the copper would violate the clearance of another net".into());
            }
            Ok(Done {
                pcb: out,
                tracks: dragged_t,
                vias: dragged_v,
            })
        }
    }
}

/// Push mode: the moved objects are removed, then inserted again with `shove_insert` (which pushes the
/// other nets' copper out of the way). The board is then put back in its original index order.
fn shove_move(pcb: &Pcb, mv: &Move, baseline: usize) -> Result<Done, String> {
    let dragged_t: Vec<usize> = mv.tracks.iter().map(|(i, _)| *i).collect();
    let dragged_v: Vec<usize> = mv.vias.iter().map(|(i, _)| *i).collect();
    let keep_t: Vec<usize> = (0..pcb.tracks.len()).filter(|i| !dragged_t.contains(i)).collect();
    let keep_v: Vec<usize> = (0..pcb.vias.len()).filter(|i| !dragged_v.contains(i)).collect();

    let mut base = pcb.clone();
    base.tracks = keep_t.iter().map(|&i| pcb.tracks[i].clone()).collect();
    base.vias = keep_v.iter().map(|&i| pcb.vias[i].clone()).collect();
    let new_t: Vec<Track> = mv.tracks.iter().map(|(_, t)| t.clone()).collect();
    let new_v: Vec<Via> = mv.vias.iter().map(|(_, v)| v.clone()).collect();

    // The one place the shove is called: the new copper is appended after the kept objects, in move order.
    let r = shove_insert(&mut base, &new_t, &new_v)?;

    // Base index of an original index: kept objects first, then the moved ones in move order.
    let (nk_t, nk_v) = (keep_t.len(), keep_v.len());
    let slot_t = |i: usize| match dragged_t.iter().position(|&d| d == i) {
        Some(k) => nk_t + k,
        None => keep_t.iter().position(|&d| d == i).expect("kept track"),
    };
    let slot_v = |i: usize| match dragged_v.iter().position(|&d| d == i) {
        Some(k) => nk_v + k,
        None => keep_v.iter().position(|&d| d == i).expect("kept via"),
    };
    let mut out = base;
    out.tracks = (0..pcb.tracks.len()).map(|i| out.tracks[slot_t(i)].clone()).collect();
    out.vias = (0..pcb.vias.len()).map(|i| out.vias[slot_v(i)].clone()).collect();

    // Pushed objects: base indices below the kept count, mapped back to the original numbering.
    let mut tracks = dragged_t.clone();
    tracks.extend(r.moved_tracks.iter().map(|&j| keep_t[j]));
    tracks.sort_unstable();
    tracks.dedup();
    let mut vias = dragged_v.clone();
    vias.extend(r.moved_vias.iter().map(|&j| keep_v[j]));
    vias.sort_unstable();
    vias.dedup();

    // The shove guarantees the moved copper; this also catches clearance against fixed copper.
    if clearance_count(&out) > baseline {
        return Err("the pushed copper would violate the clearance of a pad or a fixed object".into());
    }
    Ok(Done { pcb: out, tracks, vias })
}

/// Runs a drag of `delta` (the full move first; if it is blocked, the largest legal fraction of it).
/// Returns the new board (None when nothing changes) and the report.
fn drag(pcb: &Pcb, delta: Pt, mode: RouterMode, mv_at: &dyn Fn(Pt) -> Result<Move, String>) -> Result<(Option<Pcb>, DragReport), String> {
    let requested = mm2(delta);
    if mode == RouterMode::Ignore {
        let mv = mv_at(delta)?;
        let done = attempt(pcb, &mv, mode, 0)?;
        return Ok((Some(done.pcb.clone()), report(requested, 1.0, None, &done)));
    }
    let baseline = clearance_count(pcb);
    let first_err = match mv_at(delta).and_then(|mv| attempt(pcb, &mv, mode, baseline)) {
        Ok(done) => return Ok((Some(done.pcb.clone()), report(requested, 1.0, None, &done))),
        Err(e) => e,
    };
    // Bisection on the fraction of the move: `lo` is always legal (0 is the start), `hi` is not.
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    let mut best: Option<Done> = None;
    for _ in 0..STEPS {
        let mid = (lo + hi) / 2.0;
        match mv_at(scale_pt(delta, mid)).and_then(|mv| attempt(pcb, &mv, mode, baseline)) {
            Ok(done) => {
                lo = mid;
                best = Some(done);
            }
            Err(_) => hi = mid,
        }
    }
    match best {
        Some(done) => {
            let rep = report(requested, lo, Some(first_err), &done);
            Ok((Some(done.pcb), rep))
        }
        None => Ok((
            None,
            DragReport {
                applied: [0.0, 0.0],
                requested,
                stopped: true,
                reason: Some(first_err),
                tracks: vec![],
                vias: vec![],
            },
        )),
    }
}

fn report(requested: [f64; 2], t: f64, reason: Option<String>, done: &Done) -> DragReport {
    let stopped = reason.is_some();
    DragReport {
        applied: [requested[0] * t, requested[1] * t],
        requested,
        stopped,
        reason,
        tracks: done.tracks.clone(),
        vias: done.vias.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::rules::{Rule, RuleKind, Scope};
    use crate::model::{Footprint, Layer, NetClass, NetId};

    /// Test coordinates are offset from the board corner, so no copper sits on the board edge.
    const OFF: f64 = 5.0;

    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.board_w = Nm::from_mm(40.0);
        pcb.board_h = Nm::from_mm(40.0);
        pcb.ensure_def("RES-0603");
        pcb
    }

    /// A point in test coordinates (mm, offset by OFF).
    fn p(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x + OFF), Nm::from_mm(y + OFF)]
    }

    /// A displacement in mm (not offset).
    fn d(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn track(net: NetId, pts: &[(f64, f64)]) -> Track {
        Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: pts.iter().map(|&(x, y)| p(x, y)).collect(),
            net,
        }
    }

    fn via(net: NetId, x: f64, y: f64) -> Via {
        Via {
            pos: p(x, y),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net,
            ..Default::default()
        }
    }

    /// A 0603 part whose pad "1" (on `net`) is centred at (x, y) in test coordinates.
    fn part(pcb: &mut Pcb, des: &str, x: f64, y: f64, net: NetId) {
        let off = pcb.fp_defs.get("RES-0603").unwrap().pads[0].pos;
        let c = p(x, y);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "RES-0603".into(),
            designator: des.into(),
            comment: String::new(),
            pos: [c[0] - off[0], c[1] - off[1]],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![("1".into(), net)],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
    }

    /// Clearance and short-circuit violations (overlapping copper of two nets is a short).
    fn clearance(pcb: &Pcb) -> Vec<drc::Violation> {
        drc::run(
            pcb,
            &DrcOptions {
                only: vec!["Clearance".into(), "ShortCircuit".into()],
                max: 0,
            },
        )
    }

    /// Points of a track in test coordinates (mm, rounded to 10 um).
    fn pts_mm(t: &Track) -> Vec<(f64, f64)> {
        let r = |v: f64| (v * 1e4).round() / 1e4;
        t.points.iter().map(|q| (r(q[0].mm64() - OFF), r(q[1].mm64() - OFF))).collect()
    }

    #[test]
    fn segment_drag_pushes_the_other_net_track_and_stays_clean() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        // Z-shape of net A; its middle segment (x = 10) moves 2 mm right, the neighbours slide with it.
        pcb.tracks.push(track(a, &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (20.0, 10.0)]));
        // Net B runs vertically at x = 12.4: the moved segment (x = 12) would be 0.15 mm from it.
        pcb.tracks.push(track(b, &[(12.4, -4.0), (12.4, 4.0)]));
        assert!(clearance(&pcb).is_empty());

        let rep = drag_segment_shove(&mut pcb, 0, 1, d(2.0, 0.0), RouterMode::Push).expect("the drag runs");
        assert!(!rep.stopped, "{:?}", rep.reason);
        assert_eq!(rep.applied, [2.0, 0.0]);
        assert!(rep.tracks.contains(&0) && rep.tracks.contains(&1), "{:?}", rep.tracks);
        assert_eq!(pts_mm(&pcb.tracks[0]), vec![(0.0, 0.0), (12.0, 0.0), (12.0, 10.0), (20.0, 10.0)]);
        // The net B track was pushed away in +x, and is still the same track (same index, same net).
        assert_eq!(pcb.tracks.len(), 2);
        assert_eq!(pcb.tracks[1].net, b);
        assert!(pts_mm(&pcb.tracks[1])[0].0 > 12.4, "pushed away from the dragged segment");
        assert!(clearance(&pcb).is_empty(), "{:?}", clearance(&pcb));
    }

    #[test]
    fn via_drag_moves_the_connected_tracks_with_45_degree_corners_and_pushes() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        pcb.tracks.push(track(a, &[(0.0, 0.0), (10.0, 0.0)])); // ends on the via
        pcb.tracks.push(track(a, &[(10.0, 0.0), (18.0, 0.0)])); // starts on the via, to the right
        pcb.vias.push(via(a, 10.0, 0.0));
        pcb.tracks.push(track(b, &[(0.0, 3.0), (20.0, 3.0)])); // the via moves into it
        assert!(clearance(&pcb).is_empty());

        let rep = drag_via_shove(&mut pcb, 0, d(0.0, 2.8), RouterMode::Push).expect("the drag runs");
        assert!(!rep.stopped, "{:?}", rep.reason);
        assert_eq!(rep.vias, vec![0]);
        assert_eq!(pcb.vias[0].pos, p(10.0, 2.8));
        // The track on the left ends at the via through a diagonal leg of 2.8 mm.
        assert_eq!(pts_mm(&pcb.tracks[0]), vec![(0.0, 0.0), (7.2, 0.0), (10.0, 2.8)]);
        // The track on the right starts at the via: its first leg is a 45-degree one now.
        assert_eq!(pts_mm(&pcb.tracks[1]), vec![(10.0, 2.8), (12.8, 0.0), (18.0, 0.0)]);
        // The other-net track was pushed up, out of the via.
        assert!(pts_mm(&pcb.tracks[2])[0].1 > 3.0, "pushed up");
        assert!(clearance(&pcb).is_empty(), "{:?}", clearance(&pcb));
    }

    /// A pad of net C at (10, 14) and a net A track at y = 10 from x = 2 to 18.
    fn pad_board() -> Pcb {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let c = pcb.add_net("C", NetClass::DEFAULT);
        part(&mut pcb, "R1", 10.0, 14.0, c);
        pcb.tracks.push(track(a, &[(2.0, 10.0), (18.0, 10.0)]));
        pcb
    }

    #[test]
    fn push_stops_at_the_last_legal_position_against_a_pad() {
        let mut pcb = pad_board();
        // Dragged up by 4 mm: the end position would sit on the pad, so the drag stops short of it.
        let rep = drag_segment_shove(&mut pcb, 0, 0, d(0.0, 4.0), RouterMode::Push).expect("the drag runs");
        assert!(rep.stopped);
        assert!(rep.applied[1] > 2.5 && rep.applied[1] < 4.0, "applied {:?}", rep.applied);
        assert!(rep.reason.as_deref().unwrap_or("").contains("pad"), "{:?}", rep.reason);
        let y = pts_mm(&pcb.tracks[0])[0].1;
        assert!((y - (10.0 + rep.applied[1])).abs() < 1e-3, "y {y} applied {:?}", rep.applied);
        assert!(y > 12.0 && y < 13.5, "stopped just short of the pad: y = {y}");
        assert!(clearance(&pcb).is_empty(), "{:?}", clearance(&pcb));
    }

    #[test]
    fn walkaround_stops_at_the_pad_and_ignore_goes_through_it() {
        let mut walk = pad_board();
        let rep = drag_segment_shove(&mut walk, 0, 0, d(0.0, 4.0), RouterMode::Walkaround).expect("runs");
        assert!(rep.stopped && rep.applied[1] < 4.0, "{rep:?}");
        assert!(clearance(&walk).is_empty(), "{:?}", clearance(&walk));

        let mut free = pad_board();
        let rep = drag_segment_shove(&mut free, 0, 0, d(0.0, 4.0), RouterMode::Ignore).expect("runs");
        assert!(!rep.stopped && rep.applied == [0.0, 4.0]);
        assert!(!clearance(&free).is_empty(), "a free drag may create the violation; DRC reports it");
    }

    #[test]
    fn a_missing_track_or_via_is_an_error() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        pcb.tracks.push(track(a, &[(0.0, 0.0), (10.0, 0.0)]));
        assert!(drag_segment_shove(&mut pcb, 0, 1, d(0.0, 1.0), RouterMode::Push).is_err());
        assert!(drag_segment_shove(&mut pcb, 4, 0, d(0.0, 1.0), RouterMode::Push).is_err());
        assert!(drag_via_shove(&mut pcb, 0, d(0.0, 1.0), RouterMode::Push).is_err());
        assert_eq!(pts_mm(&pcb.tracks[0]), vec![(0.0, 0.0), (10.0, 0.0)]);
    }

    #[test]
    fn the_board_edge_rule_is_kept_by_a_push_drag() {
        // Net B is dragged down towards net A, which lies 0.65 mm from the board edge (min 0.5 mm).
        // A may be pushed only as far as the edge rule allows; the drag must keep the edge clean.
        let mut pcb = board();
        pcb.rules
            .add(Rule {
                name: "Edge".into(),
                enabled: true,
                priority: 1,
                scope: Scope::All,
                scope2: Scope::All,
                kind: RuleKind::BoardOutlineClearance { min: Nm::from_mm(0.5) },
            })
            .unwrap();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        let raw = |net, y: f64| Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: vec![[Nm::from_mm(5.0), Nm::from_mm(y)], [Nm::from_mm(25.0), Nm::from_mm(y)]],
            net,
        };
        pcb.tracks.push(raw(a, 0.65));
        pcb.tracks.push(raw(b, 2.0));
        let rep = drag_segment_shove(&mut pcb, 1, 0, [Nm::ZERO, Nm::from_mm(-1.5)], RouterMode::Push).expect("runs");
        assert!(rep.stopped, "{rep:?}");
        let edge = drc::run(
            &pcb,
            &DrcOptions {
                only: vec!["BoardOutlineClearance".into()],
                max: 0,
            },
        );
        assert!(edge.is_empty(), "{edge:?}");
        assert!(clearance(&pcb).is_empty(), "{:?}", clearance(&pcb));
    }
}
