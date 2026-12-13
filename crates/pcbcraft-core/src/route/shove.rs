//! Push-and-shove: when a new track or via would
//! violate clearance against copper of other nets, the movable copper is pushed aside instead of
//! being walked around. This module keeps the original entry point `shove_insert`; the engine is
//! `route::shove2`. Pads, pours, regions, fills and the board edge never move: a push that would
//! hit them is walked around, and when no walk fits the shove fails and the board is restored.

use crate::model::{Pcb, Track, Via};

#[derive(Clone, Debug, Default)]
pub struct ShoveResult {
    /// Indices of tracks/vias that were changed.
    pub moved_tracks: Vec<usize>,
    pub moved_vias: Vec<usize>,
}

/// Inserts `tracks`/`vias` into `pcb`, pushing other-net tracks and vias out of the way. On failure the
/// board is left unchanged and the reason returned.
pub fn shove_insert(pcb: &mut Pcb, tracks: &[Track], vias: &[Via]) -> Result<ShoveResult, String> {
    super::shove2::shove_items(pcb, tracks, vias).map(|o| ShoveResult {
        moved_tracks: o.moved_tracks,
        moved_vias: o.moved_vias,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drc::{self, DrcOptions};
    use crate::model::rules::{Rule, RuleKind, Scope};
    use crate::model::{BoardItem, Footprint, Layer, NetClass, NetId};
    use crate::units::Nm;

    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.board_w = Nm::from_mm(40.0);
        pcb.board_h = Nm::from_mm(40.0);
        pcb.ensure_def("RES-0603");
        pcb
    }

    fn pt(x: f64, y: f64) -> crate::units::Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn track(net: NetId, pts: &[(f64, f64)]) -> Track {
        Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: pts.iter().map(|&(x, y)| pt(x, y)).collect(),
            net,
        }
    }

    fn via(net: NetId, x: f64, y: f64) -> Via {
        Via {
            pos: pt(x, y),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net,
            ..Default::default()
        }
    }

    /// A 0603 part whose pad "1" (on `net`) is centred at (x, y) mm.
    fn part(pcb: &mut Pcb, des: &str, x: f64, y: f64, net: NetId) -> usize {
        let off = {
            let def = pcb.fp_defs.get("RES-0603").unwrap();
            def.pads[0].pos
        };
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "RES-0603".into(),
            designator: des.into(),
            comment: String::new(),
            pos: [Nm::from_mm(x) - off[0], Nm::from_mm(y) - off[1]],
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
        pcb.footprints.len() - 1
    }

    fn clearance_errors(pcb: &Pcb) -> Vec<crate::drc::Violation> {
        drc::run(
            pcb,
            &DrcOptions {
                only: vec!["Clearance".into()],
                max: 0,
            },
        )
    }

    /// Distance between the two track segments as the DRC measures it.
    fn gap(pcb: &Pcb, a: BoardItem, b: BoardItem) -> f64 {
        let sa = crate::board::geom2d::item_shape(pcb, a, Layer::Top);
        let sb = crate::board::geom2d::item_shape(pcb, b, Layer::Top);
        crate::board::geom2d::distance(&sa, &sb).0.mm64()
    }

    #[test]
    fn a_parallel_track_of_another_net_is_pushed_by_the_missing_gap() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        pcb.tracks.push(track(a, &[(5.0, 10.0), (25.0, 10.0)]));
        // 0.4 mm centre to centre, 0.25 mm wide: a 0.15 mm gap against the 0.2 mm default clearance.
        let new = track(b, &[(5.0, 10.4), (25.0, 10.4)]);
        let r = shove_insert(&mut pcb, &[new], &[]).expect("the shove succeeds");
        assert_eq!(r.moved_tracks, vec![0]);
        assert!(r.moved_vias.is_empty());
        assert!(clearance_errors(&pcb).is_empty(), "{:?}", clearance_errors(&pcb));
        // The pushed track moved away from the new one by about the missing 0.06 mm.
        let y_mid = pcb.tracks[0].points[1][1].mm64();
        assert!(y_mid < 10.0 && y_mid > 9.85, "y = {y_mid}");
        assert!(gap(&pcb, BoardItem::TrackSeg { track: 0, seg: 1 }, BoardItem::TrackSeg { track: 1, seg: 0 }) >= 0.2 - 1e-6);
        // A free track keeps its length and its x extent; only its height changes.
        let (first, last) = (pcb.tracks[0].points[0], *pcb.tracks[0].points.last().unwrap());
        assert_eq!((first[0], last[0]), (pt(5.0, 0.0)[0], pt(25.0, 0.0)[0]));
        assert!((first[1].mm64() - y_mid).abs() < 1e-6 && (last[1].mm64() - y_mid).abs() < 1e-6);
    }

    #[test]
    fn a_via_is_pushed_perpendicular_away_from_the_new_track() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        pcb.vias.push(via(a, 15.0, 10.3));
        let new = track(b, &[(5.0, 10.0), (25.0, 10.0)]);
        let r = shove_insert(&mut pcb, &[new], &[]).expect("the shove succeeds");
        assert_eq!(r.moved_vias, vec![0]);
        assert!(pcb.vias[0].pos[1].mm64() > 10.3, "the via moved up, away from the track");
        assert!((pcb.vias[0].pos[0].mm64() - 15.0).abs() < 1e-6, "perpendicular: x unchanged");
        assert!(clearance_errors(&pcb).is_empty(), "{:?}", clearance_errors(&pcb));
    }

    #[test]
    fn a_chain_of_tracks_pushes_the_next_one() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        let c = pcb.add_net("C", NetClass::DEFAULT);
        // T1 (net A) is just clear of T2 (net C); the new track pushes T1 into T2.
        pcb.tracks.push(track(a, &[(5.0, 10.4), (25.0, 10.4)]));
        pcb.tracks.push(track(c, &[(5.0, 10.86), (25.0, 10.86)]));
        assert!(clearance_errors(&pcb).is_empty());
        let new = track(b, &[(5.0, 10.0), (25.0, 10.0)]);
        let r = shove_insert(&mut pcb, &[new], &[]).expect("the chain shove succeeds");
        assert_eq!(r.moved_tracks, vec![0, 1]);
        assert!(clearance_errors(&pcb).is_empty(), "{:?}", clearance_errors(&pcb));
    }

    #[test]
    fn a_pad_in_the_way_fails_and_leaves_the_board_unchanged() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        let c = pcb.add_net("C", NetClass::DEFAULT);
        // A pad of net C right where the new track goes.
        part(&mut pcb, "R1", 15.0, 10.3, c);
        pcb.tracks.push(track(a, &[(5.0, 20.0), (25.0, 20.0)]));
        let before_tracks = pcb.tracks.len();
        let before_pts = pcb.tracks[0].points.clone();
        let new = track(b, &[(5.0, 10.0), (25.0, 10.0)]);
        let err = shove_insert(&mut pcb, &[new], &[]).expect_err("the pad blocks the new track");
        assert!(err.contains("pad R1-1"), "{err}");
        assert_eq!(pcb.tracks.len(), before_tracks);
        assert_eq!(pcb.tracks[0].points, before_pts);
    }

    #[test]
    fn a_track_pushed_into_a_pad_is_walked_around_or_rolled_back() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        let c = pcb.add_net("C", NetClass::DEFAULT);
        // T0 at y 10 would be pushed to ~9.94; a pad whose top edge is at 9.65 is clear now, not after.
        let half = pcb.fp_defs["RES-0603"].pads[0].size[1].mm64() / 2.0;
        part(&mut pcb, "R1", 15.0, 9.65 - half, c);
        pcb.tracks.push(track(a, &[(5.0, 10.0), (25.0, 10.0)]));
        let before = pcb.tracks[0].points.clone();
        let new = track(b, &[(5.0, 10.4), (25.0, 10.4)]);
        match shove_insert(&mut pcb, &[new], &[]) {
            // The walk-around of the pad succeeded: the board must be clean.
            Ok(_) => assert!(clearance_errors(&pcb).is_empty(), "{:?}", clearance_errors(&pcb)),
            // No walk fits: the board is restored.
            Err(e) => {
                assert!(e.contains("pad R1-1") || e.contains("cannot be pushed"), "{e}");
                assert_eq!(pcb.tracks.len(), 1);
                assert_eq!(pcb.tracks[0].points, before);
            }
        }
    }

    #[test]
    fn a_pushed_track_stays_within_the_board() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        pcb.tracks.push(track(a, &[(5.0, 20.0), (25.0, 20.0)]));
        let new = track(b, &[(5.0, 20.4), (25.0, 20.4)]);
        shove_insert(&mut pcb, &[new], &[]).expect("the shove succeeds");
        let board_check = drc::run(
            &pcb,
            &DrcOptions {
                only: vec!["BoardOutlineClearance".into()],
                max: 0,
            },
        );
        assert!(board_check.is_empty(), "{board_check:?}");
        let inside = |t: &Track| {
            t.points
                .iter()
                .all(|p| p[0].mm64() > 0.0 && p[0].mm64() < 40.0 && p[1].mm64() > 0.0 && p[1].mm64() < 40.0)
        };
        assert!(pcb.tracks.iter().all(inside));
    }

    #[test]
    fn leaving_the_board_fails_or_walks_around() {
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
        // Track at y 0.65 (edge gap 0.525 mm) is pushed up towards the edge: it would leave the edge clearance.
        pcb.tracks.push(track(a, &[(5.0, 0.65), (25.0, 0.65)]));
        let before = pcb.tracks[0].points.clone();
        let new = track(b, &[(5.0, 1.05), (25.0, 1.05)]);
        match shove_insert(&mut pcb, &[new], &[]) {
            Ok(_) => {
                let v = drc::run(
                    &pcb,
                    &DrcOptions {
                        only: vec!["BoardOutlineClearance".into()],
                        max: 0,
                    },
                );
                assert!(v.is_empty(), "{v:?}");
            }
            Err(e) => {
                assert!(e.contains("board edge") || e.contains("cannot be pushed"), "{e}");
                assert_eq!(pcb.tracks[0].points, before);
                assert_eq!(pcb.tracks.len(), 1);
            }
        }
    }

    #[test]
    fn a_successful_shove_is_clean_for_the_clearance_check() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        pcb.tracks.push(track(a, &[(5.0, 10.0), (15.0, 10.0), (15.0, 5.0)]));
        pcb.vias.push(via(a, 25.0, 12.0));
        let new = vec![track(b, &[(5.0, 10.4), (25.0, 10.4)])];
        let vias = vec![via(b, 20.0, 14.0)];
        shove_insert(&mut pcb, &new, &vias).expect("the shove succeeds");
        assert!(clearance_errors(&pcb).is_empty(), "{:?}", clearance_errors(&pcb));
    }
}
