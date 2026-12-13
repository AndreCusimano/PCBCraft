//! Merge of collinear track segments that meet end to end.
//!
//! Two tracks join at a point P when the last point of one is P and the first point of the other is P,
//! on the same layer, same net, same width, not locked, and both run on in the same direction through P
//! (no corner, no fold). The join is merged into one track only when nothing else connects there: no
//! other track end at P (any layer), no track passing through P on its layer, no via, no pad and no arc
//! covering P. The point P is then dropped from the polyline, so the two segments become one.
//!
//! The editor calls it after a handle drag and after a move, with the points the edit left (`at`), so a
//! join that was there before the edit is not touched.

use super::geom2d;
use super::padgeom;
use super::prim::{self, disc, stadium};
use crate::model::{BoardItem, Layer, Pcb};
use crate::units::{Nm, Pt};
use std::collections::HashMap;

/// Where the tracks of the board went in a merge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeMap {
    /// For each track before the merge: its index now, and for each of its segments the index of the
    /// segment now (two segments merged into one share it).
    pub tracks: Vec<(usize, Vec<usize>)>,
}

impl MergeMap {
    /// The identity map for a board of these tracks (`segs[t]` = segment count of track `t`).
    pub fn identity(segs: &[usize]) -> Self {
        MergeMap {
            tracks: segs.iter().enumerate().map(|(t, &n)| (t, (0..n).collect())).collect(),
        }
    }

    /// The new index of track `t`.
    pub fn track(&self, t: usize) -> Option<usize> {
        self.tracks.get(t).map(|e| e.0)
    }

    /// The new (track, segment) of segment `k` of track `t`.
    pub fn seg(&self, t: usize, k: usize) -> Option<(usize, usize)> {
        let (nt, segs) = self.tracks.get(t)?;
        Some((*nt, *segs.get(k)?))
    }
}

/// Merges every collinear pair of tracks that meets end to end at a point of `at` (None: any point of
/// the board). Returns where each track and segment of the board went.
pub fn merge_collinear_tracks(pcb: &mut Pcb, at: Option<&[Pt]>) -> MergeMap {
    let segs0: Vec<usize> = pcb.tracks.iter().map(|t| t.points.len().saturating_sub(1)).collect();
    let mut track_orig: Vec<Vec<usize>> = (0..segs0.len()).map(|t| vec![t]).collect();
    // For each current segment, the original (track, segment) pairs it stands for.
    let mut seg_orig: Vec<Vec<Vec<(usize, usize)>>> = segs0.iter().enumerate().map(|(t, &n)| (0..n).map(|k| vec![(t, k)]).collect()).collect();
    while let Some((i, j)) = find_join(pcb, at) {
        let (pi, pj) = (pcb.tracks[i].points.clone(), pcb.tracks[j].points.clone());
        let ni = pi.len();
        let mut pts: Vec<Pt> = pi[..ni - 1].to_vec();
        pts.extend_from_slice(&pj[1..]);
        let mut segs: Vec<Vec<(usize, usize)>> = seg_orig[i][..ni - 2].to_vec();
        let mut joint = seg_orig[i][ni - 2].clone();
        joint.extend(seg_orig[j][0].iter().copied());
        segs.push(joint);
        segs.extend(seg_orig[j][1..].iter().cloned());
        pcb.tracks[i].points = pts;
        seg_orig[i] = segs;
        let moved = track_orig[j].clone();
        track_orig[i].extend(moved);
        pcb.tracks.remove(j);
        seg_orig.remove(j);
        track_orig.remove(j);
    }
    let mut map = MergeMap::identity(&segs0);
    for (c, origs) in track_orig.iter().enumerate() {
        for &t in origs {
            map.tracks[t].0 = c;
        }
    }
    for segs in seg_orig.iter() {
        for (s, list) in segs.iter().enumerate() {
            for &(t, k) in list {
                map.tracks[t].1[k] = s;
            }
        }
    }
    map
}

/// The first joinable pair (i, j) on the board: track `i` ends at P where track `j` starts.
fn find_join(pcb: &Pcb, at: Option<&[Pt]>) -> Option<(usize, usize)> {
    let key = |p: Pt| (p[0].0, p[1].0);
    let mut starts: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (j, t) in pcb.tracks.iter().enumerate() {
        if let Some(p) = t.points.first() {
            starts.entry(key(*p)).or_default().push(j);
        }
    }
    for (i, ti) in pcb.tracks.iter().enumerate() {
        let n = ti.points.len();
        if n < 2 {
            continue;
        }
        let p = ti.points[n - 1];
        let Some(cands) = starts.get(&key(p)) else { continue };
        if at.is_some_and(|a| !a.contains(&p)) {
            continue;
        }
        for &j in cands {
            if j != i && joinable(pcb, i, j) && !blocked(pcb, i, j, p) {
                return Some((i, j));
            }
        }
    }
    None
}

/// Same layer, net, width, unlocked, and the two segments at the joint run on in one direction.
fn joinable(pcb: &Pcb, i: usize, j: usize) -> bool {
    let (ti, tj) = (&pcb.tracks[i], &pcb.tracks[j]);
    if ti.layer != tj.layer || ti.net != tj.net || ti.width != tj.width || ti.locked || tj.locked || tj.points.len() < 2 {
        return false;
    }
    let (n, p) = (ti.points.len(), ti.points[ti.points.len() - 1]);
    let a = ti.points[n - 2];
    let b = tj.points[1];
    let d1 = [(p[0].0 - a[0].0) as i128, (p[1].0 - a[1].0) as i128];
    let d2 = [(b[0].0 - p[0].0) as i128, (b[1].0 - p[1].0) as i128];
    d1[0] * d2[1] - d1[1] * d2[0] == 0 && d1[0] * d2[0] + d1[1] * d2[1] > 0
}

/// True when something other than tracks i and j connects at `p`: a track end, a track through it, a via,
/// a pad or an arc. The joint segments of i and j are not counted.
fn blocked(pcb: &Pcb, i: usize, j: usize, p: Pt) -> bool {
    let pc = disc(geom2d::v(p), 0.0);
    let touch = |g: (Nm, Pt, Pt)| g.0 .0 <= 0;
    for (t, tr) in pcb.tracks.iter().enumerate() {
        let n = tr.points.len();
        if n < 2 {
            continue;
        }
        // Ends: the joint ends of i (last) and j (first) are the join itself.
        for (e, q) in [(0usize, tr.points[0]), (n - 1, tr.points[n - 1])] {
            let joint = (t == i && e == n - 1) || (t == j && e == 0);
            if !joint && q == p {
                return true;
            }
        }
        for k in 0..n - 1 {
            let joint = (t == i && k == n - 2) || (t == j && k == 0);
            if joint || tr.layer != pcb.tracks[i].layer {
                continue;
            }
            let s = stadium(geom2d::v(tr.points[k]), geom2d::v(tr.points[k + 1]), 0.0);
            if touch(prim::distance(&pc, &s)) {
                return true;
            }
        }
    }
    let layer: Layer = pcb.tracks[i].layer;
    for v in &pcb.vias {
        if touch(prim::distance(&pc, &disc(geom2d::v(v.pos), v.dia.0 as f64 / 2.0))) {
            return true;
        }
    }
    for (fi, f) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(f) else { continue };
        for pad in 0..def.pads.len() {
            let shape = padgeom::pad_shape_on(pcb, fi, pad, layer);
            if !shape.is_empty() && touch(prim::shape_distance(&pc, &shape)) {
                return true;
            }
        }
    }
    for ai in 0..pcb.arcs.len() {
        if let Some(pr) = prim::item_prim(pcb, BoardItem::Arc(ai), layer) {
            if touch(prim::distance(&pc, &pr)) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{NetId, Track, Via};

    fn p(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn track(pcb: &mut Pcb, layer: Layer, pts: &[(f64, f64)], net: u32, width: f64) {
        pcb.tracks.push(Track {
            locked: false,
            layer,
            width: Nm::from_mm(width),
            points: pts.iter().map(|&(x, y)| p(x, y)).collect(),
            net: NetId(net),
        });
    }

    fn pts_mm(t: &Track) -> Vec<(f64, f64)> {
        t.points
            .iter()
            .map(|q| ((q[0].mm64() * 1e4).round() / 1e4, (q[1].mm64() * 1e4).round() / 1e4))
            .collect()
    }

    #[test]
    fn two_and_two_mm_become_one_four_mm_track() {
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (2.0, 0.0)], 1, 0.25);
        track(&mut pcb, Layer::Top, &[(2.0, 0.0), (4.0, 0.0)], 1, 0.25);
        let map = merge_collinear_tracks(&mut pcb, None);
        assert_eq!(pcb.tracks.len(), 1);
        assert_eq!(pts_mm(&pcb.tracks[0]), vec![(0.0, 0.0), (4.0, 0.0)]);
        assert_eq!(map.track(0), Some(0));
        assert_eq!(map.track(1), Some(0));
        assert_eq!(map.seg(0, 0), Some((0, 0)));
        assert_eq!(map.seg(1, 0), Some((0, 0)), "both halves are the one segment now");
    }

    #[test]
    fn a_via_pad_or_t_track_at_the_joint_blocks_the_merge() {
        let base = || {
            let mut pcb = Pcb::default();
            track(&mut pcb, Layer::Top, &[(0.0, 0.0), (2.0, 0.0)], 1, 0.25);
            track(&mut pcb, Layer::Top, &[(2.0, 0.0), (4.0, 0.0)], 1, 0.25);
            pcb
        };
        let mut via = base();
        via.vias.push(Via {
            pos: p(2.0, 0.0),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: NetId(1),
            ..Default::default()
        });
        merge_collinear_tracks(&mut via, None);
        assert_eq!(via.tracks.len(), 2, "a via at the joint");

        let mut t_track = base();
        track(&mut t_track, Layer::Top, &[(2.0, 0.0), (2.0, 3.0)], 2, 0.25);
        merge_collinear_tracks(&mut t_track, None);
        assert_eq!(t_track.tracks.len(), 3, "a third track end at the joint");

        let mut through = base();
        track(&mut through, Layer::Top, &[(1.0, -2.0), (3.0, 2.0)], 2, 0.25);
        merge_collinear_tracks(&mut through, None);
        assert_eq!(through.tracks.len(), 3, "a track passing through the joint");
    }

    #[test]
    fn a_pad_on_the_joint_blocks_the_merge() {
        use crate::model::Footprint;
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (2.0, 0.0)], 1, 0.25);
        track(&mut pcb, Layer::Top, &[(2.0, 0.0), (4.0, 0.0)], 1, 0.25);
        // Two 1 mm pads at the same point (zero pitch) centred on the joint.
        let def = crate::board::conn_ties::two_pad_net_tie("P", Nm::ZERO, [Nm::from_mm(1.0), Nm::from_mm(1.0)], Nm::from_mm(0.3));
        pcb.fp_defs.insert("P".into(), def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "P".into(),
            designator: "P1".into(),
            comment: String::new(),
            pos: p(2.0, 0.0),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        merge_collinear_tracks(&mut pcb, None);
        assert_eq!(pcb.tracks.len(), 2, "a pad covers the joint");
    }

    #[test]
    fn a_corner_is_not_merged_and_other_nets_widths_layers_stay() {
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (2.0, 0.0)], 1, 0.25);
        track(&mut pcb, Layer::Top, &[(2.0, 0.0), (2.0, 2.0)], 1, 0.25);
        merge_collinear_tracks(&mut pcb, None);
        assert_eq!(pcb.tracks.len(), 2, "a corner");

        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (2.0, 0.0)], 1, 0.25);
        track(&mut pcb, Layer::Top, &[(2.0, 0.0), (4.0, 0.0)], 2, 0.25);
        merge_collinear_tracks(&mut pcb, None);
        assert_eq!(pcb.tracks.len(), 2, "other net");

        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (2.0, 0.0)], 1, 0.25);
        track(&mut pcb, Layer::Top, &[(2.0, 0.0), (4.0, 0.0)], 1, 0.3);
        merge_collinear_tracks(&mut pcb, None);
        assert_eq!(pcb.tracks.len(), 2, "other width");

        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (2.0, 0.0)], 1, 0.25);
        track(&mut pcb, Layer::Bottom, &[(2.0, 0.0), (4.0, 0.0)], 1, 0.25);
        merge_collinear_tracks(&mut pcb, None);
        assert_eq!(pcb.tracks.len(), 2, "other layer");

        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (2.0, 0.0)], 1, 0.25);
        track(&mut pcb, Layer::Top, &[(4.0, 0.0), (2.0, 0.0)], 1, 0.25);
        merge_collinear_tracks(&mut pcb, None);
        assert_eq!(pcb.tracks.len(), 2, "a fold back is not one direction");
    }

    #[test]
    fn only_the_given_points_are_merged() {
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (2.0, 0.0)], 1, 0.25);
        track(&mut pcb, Layer::Top, &[(2.0, 0.0), (4.0, 0.0)], 1, 0.25);
        merge_collinear_tracks(&mut pcb, Some(&[p(9.0, 9.0)]));
        assert_eq!(pcb.tracks.len(), 2, "the joint is not in the list");
        merge_collinear_tracks(&mut pcb, Some(&[p(2.0, 0.0)]));
        assert_eq!(pcb.tracks.len(), 1);
    }

    #[test]
    fn a_track_with_a_joint_keeps_its_other_segments_mapped() {
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (0.0, 1.0), (2.0, 1.0)], 1, 0.25);
        track(&mut pcb, Layer::Top, &[(2.0, 1.0), (5.0, 1.0)], 1, 0.25);
        track(&mut pcb, Layer::Top, &[(5.0, 1.0), (5.0, 4.0)], 1, 0.25);
        let map = merge_collinear_tracks(&mut pcb, None);
        assert_eq!(pcb.tracks.len(), 2);
        assert_eq!(pts_mm(&pcb.tracks[0]), vec![(0.0, 0.0), (0.0, 1.0), (5.0, 1.0)]);
        assert_eq!(map.seg(0, 0), Some((0, 0)));
        assert_eq!(map.seg(0, 1), Some((0, 1)));
        assert_eq!(map.seg(1, 0), Some((0, 1)), "the merged segment");
        assert_eq!(map.seg(2, 0), Some((1, 0)), "the untouched track");
        assert_eq!(map.track(2), Some(1));
    }
}
