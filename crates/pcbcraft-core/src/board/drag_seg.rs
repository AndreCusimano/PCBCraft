//! Drag of one track segment or one board line, perpendicular to itself.
//!
//! The segment's two end points move by the same offset across its direction; the offset along the
//! segment is dropped. The neighbouring segments of the track stay attached: each one keeps its
//! direction and slides its shared end to the moved line (see `edit_tracks::join_side`). When that is
//! not possible (parallel neighbour, or the neighbour would fold back) a 45-degree joint is inserted.
//! A track end (no neighbour on that side, typically a pad or a via) keeps its outer point and gets a
//! 45-degree joint to the moved line.
//!
//! Tracks of the same net and layer that end on a vertex the move replaced, and vias of the same net on
//! such a vertex, follow to the new corner. Board lines follow the same way: a line on the same layer
//! whose end is within 1 um of a moved end moves that end along.
//!
//! Geometry works in f64 millimetres and rounds back to whole nanometres, as `edit_tracks` does.

use crate::board::edit_tracks::join_side;
use crate::model::{NetId, Pcb};
use crate::units::{Nm, Pt};
use std::f64::consts::FRAC_PI_4;

type P = [f64; 2];

/// Geometry tolerance in millimetres (1 nm).
const EPS: f64 = 1e-6;
/// Touching tolerance in nanometres (1 um).
const TOUCH_NM: i64 = 1000;

fn mm(p: Pt) -> P {
    [p[0].mm64(), p[1].mm64()]
}

fn to_pt(p: P) -> Pt {
    [Nm::from_mm(p[0]), Nm::from_mm(p[1])]
}

fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

fn scale(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k]
}

fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn len(a: P) -> f64 {
    dot(a, a).sqrt()
}

/// The unit normal of a unit direction: a left turn of 90 degrees.
fn normal(u: P) -> P {
    [-u[1], u[0]]
}

/// True when two board points lie within the touching tolerance of each other.
fn touches(a: Pt, b: Pt) -> bool {
    (a[0].0 - b[0].0).abs() <= TOUCH_NM && (a[1].0 - b[1].0).abs() <= TOUCH_NM
}

/// The 45-degree joint from the fixed outer point `o` to the moved line through `m`. `fwd` is the
/// direction from the joint into the segment; the joint leaves `o` at 45 degrees to the moved line on the
/// side it lies. None when no such joint exists.
fn end_joint(o: P, m: P, fwd: P, nrm: P) -> Option<P> {
    let h = dot(sub(o, m), nrm);
    for th in [FRAC_PI_4, -FRAC_PI_4] {
        let (c, s) = (th.cos(), th.sin());
        let r = [fwd[0] * c - fwd[1] * s, fwd[0] * s + fwd[1] * c];
        let den = dot(r, nrm);
        if den.abs() < 1e-12 {
            continue;
        }
        // o + k r lies on the moved line: h + k den = 0.
        let k = -h / den;
        if k > EPS {
            return Some(add(o, scale(r, k)));
        }
    }
    None
}

/// The result of moving one segment of a track.
#[derive(Clone, Debug, PartialEq)]
pub struct SegMove {
    /// The new vertex list of the track.
    pub points: Vec<Pt>,
    /// Index of the moved segment in `points` (it runs from `points[seg]` to `points[seg + 1]`).
    pub seg: usize,
    /// Vertices the move took away, each with its replacement: a track or via on the old vertex follows.
    pub replaced: Vec<(Pt, Pt)>,
}

/// The offset of `delta` across the unit direction `u`: its component along `u` is dropped.
fn across(u: P, delta: Pt) -> P {
    let d = mm(delta);
    scale(normal(u), dot(d, normal(u)))
}

/// Moves segment `seg` of the polyline `pts` across its direction by `delta` (the part of `delta` along
/// the segment is ignored). None when the segment doesn't exist, has no length, or the move is zero.
pub fn move_track_segment(pts: &[Pt], seg: usize, delta: Pt) -> Option<SegMove> {
    let n = pts.len();
    if n < 2 || seg + 1 >= n {
        return None;
    }
    let v: Vec<P> = pts.iter().map(|&p| mm(p)).collect();
    let (a0, b0) = (v[seg], v[seg + 1]);
    let e = sub(b0, a0);
    let l = len(e);
    if l < EPS {
        return None;
    }
    let u = scale(e, 1.0 / l);
    let nrm = normal(u);
    let d = across(u, delta);
    if len(d) < EPS {
        return None;
    }
    let (pa, pb) = (add(a0, d), add(b0, d));

    // Left side: the old corner a0 is re-intersected, or a 45-degree joint leaves a0 (a track end keeps a0).
    let left: Vec<P> = if seg == 0 {
        vec![a0, end_joint(a0, pa, u, nrm)?]
    } else {
        join_side(v[seg - 1], sub(a0, v[seg - 1]), a0, pa, e)?
    };
    // Right side, listed from the moved segment to b0.
    let right: Vec<P> = if seg + 2 >= n {
        vec![end_joint(b0, pb, scale(u, -1.0), nrm)?, b0]
    } else {
        let mut r = join_side(v[seg + 2], sub(b0, v[seg + 2]), b0, pb, e)?;
        r.reverse();
        r
    };

    // Raw list; the moved segment starts at raw index `ks`.
    let ks = seg + left.len() - 1;
    let mut raw: Vec<P> = v[..seg].to_vec();
    raw.extend_from_slice(&left);
    raw.extend_from_slice(&right);
    raw.extend_from_slice(&v[seg + 2..]);

    let mut points: Vec<Pt> = vec![];
    let mut start: Option<usize> = None;
    for (i, &p) in raw.iter().enumerate() {
        let q = to_pt(p);
        if points.last() == Some(&q) {
            // The moved segment starts on the point before it.
            if i == ks {
                start = Some(points.len() - 1);
            }
            continue;
        }
        if i == ks {
            start = Some(points.len());
        }
        points.push(q);
    }
    if points.len() < 2 {
        return None;
    }
    // A moved segment that collapsed to a point (a parallel neighbour, see the tests) keeps the index of
    // the joint it started at, clamped to a segment that exists.
    let seg_new = start?.min(points.len() - 2);

    let mut replaced = vec![];
    if left.len() == 1 {
        replaced.push((to_pt(a0), to_pt(left[0])));
    }
    if right.len() == 1 {
        replaced.push((to_pt(b0), to_pt(right[0])));
    }
    Some(SegMove {
        points,
        seg: seg_new,
        replaced,
    })
}

/// Moves segment `seg` of track `track` across its direction by `delta`, and lets the same-net tracks on
/// the same layer and the same-net vias on each replaced vertex follow to its replacement. Returns the new
/// index of the moved segment, or None when nothing moves (the pcb is then left as it was).
pub fn drag_track_segment(pcb: &mut Pcb, track: usize, seg: usize, delta: Pt) -> Option<usize> {
    let t = pcb.tracks.get(track)?;
    let (layer, net) = (t.layer, t.net);
    let mv = move_track_segment(&t.points, seg, delta)?;
    pcb.tracks[track].points = mv.points;
    for (old, new) in mv.replaced {
        if net != NetId::NONE {
            for (ti, o) in pcb.tracks.iter_mut().enumerate() {
                if ti != track && o.net == net && o.layer == layer {
                    for p in o.points.iter_mut().filter(|p| touches(**p, old)) {
                        *p = new;
                    }
                }
            }
            for v in pcb.vias.iter_mut().filter(|v| v.net == net && touches(v.pos, old)) {
                v.pos = new;
            }
        }
    }
    Some(mv.seg)
}

/// Moves board line `idx` across its direction by `delta`. The lines on the same layer whose end touches an
/// end of it move that end along, so the chain stays connected. False when the line doesn't exist, has no
/// length, or the move is zero.
pub fn drag_line(pcb: &mut Pcb, idx: usize, delta: Pt) -> bool {
    let Some(l) = pcb.lines.get(idx) else { return false };
    let (a, b, layer) = (l.a, l.b, l.layer);
    let e = sub(mm(b), mm(a));
    let ln = len(e);
    if ln < EPS {
        return false;
    }
    let u = scale(e, 1.0 / ln);
    let d = across(u, delta);
    if len(d) < EPS {
        return false;
    }
    let dt = to_pt(d);
    let shift = |p: Pt| [Nm(p[0].0 + dt[0].0), Nm(p[1].0 + dt[1].0)];
    let (na, nb) = (shift(a), shift(b));
    for (j, o) in pcb.lines.iter_mut().enumerate() {
        if j == idx || o.layer != layer {
            continue;
        }
        for p in [&mut o.a, &mut o.b] {
            if touches(*p, a) {
                *p = na;
            } else if touches(*p, b) {
                *p = nb;
            }
        }
    }
    let l = &mut pcb.lines[idx];
    l.a = na;
    l.b = nb;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BoardLine, Layer, Track, Via};

    fn p(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn pts_mm(pts: &[Pt]) -> Vec<(f64, f64)> {
        pts.iter()
            .map(|q| ((q[0].mm64() * 1e4).round() / 1e4, (q[1].mm64() * 1e4).round() / 1e4))
            .collect()
    }

    /// Direction angles (degrees) of the segments of a polyline.
    fn angles(pts: &[(f64, f64)]) -> Vec<f64> {
        pts.windows(2).map(|w| (w[1].1 - w[0].1).atan2(w[1].0 - w[0].0).to_degrees()).collect()
    }

    fn track(pcb: &mut Pcb, layer: Layer, pts: &[(f64, f64)], net: u32) {
        pcb.tracks.push(Track {
            locked: false,
            layer,
            width: Nm::from_mm(0.25),
            points: pts.iter().map(|&(x, y)| p(x, y)).collect(),
            net: NetId(net),
        });
    }

    #[test]
    fn u_shape_middle_segment_keeps_right_angles() {
        // Verticals joined by a horizontal bar; the bar moves up 3 mm and both verticals grow.
        let pts = [p(0.0, 0.0), p(0.0, 10.0), p(10.0, 10.0), p(10.0, 0.0)];
        let mv = move_track_segment(&pts, 1, p(0.0, 3.0)).expect("the segment moves");
        assert_eq!(pts_mm(&mv.points), vec![(0.0, 0.0), (0.0, 13.0), (10.0, 13.0), (10.0, 0.0)]);
        assert_eq!(mv.seg, 1);
        assert_eq!(mv.replaced.len(), 2, "both corners are re-intersected, so both vertices are replaced");
        for a in angles(&pts_mm(&mv.points)).windows(2) {
            assert!(((a[1] - a[0]).abs() - 90.0).abs() < 1e-3, "right angles kept: {a:?}");
        }
    }

    #[test]
    fn the_part_of_the_delta_along_the_segment_is_dropped() {
        // The bar is horizontal, so only its vertical part of (4, 3) counts.
        let pts = [p(0.0, 0.0), p(0.0, 10.0), p(10.0, 10.0), p(10.0, 0.0)];
        let mv = move_track_segment(&pts, 1, p(4.0, 3.0)).expect("moves");
        assert_eq!(pts_mm(&mv.points), vec![(0.0, 0.0), (0.0, 13.0), (10.0, 13.0), (10.0, 0.0)]);
    }

    #[test]
    fn diagonal_corners_keep_45_degrees() {
        // Vertical, a 45-degree diagonal, then horizontal. The diagonal moves 2 mm across itself.
        let pts = [p(0.0, 0.0), p(0.0, 10.0), p(5.0, 15.0), p(15.0, 15.0)];
        let d = std::f64::consts::FRAC_1_SQRT_2;
        let mv = move_track_segment(&pts, 1, p(-2.0 * d, 2.0 * d)).expect("moves");
        let out = pts_mm(&mv.points);
        assert_eq!(out.len(), 4, "the corners are re-intersected, no joint is added: {out:?}");
        // Every segment stays on a multiple of 45 degrees.
        for a in angles(&out) {
            let r = a.rem_euclid(45.0);
            assert!(r.min(45.0 - r) < 1e-3, "angle {a} is not a multiple of 45");
        }
        // The moved segment keeps the diagonal direction and sits 2 mm across the old one.
        let (s, t) = (out[1], out[2]);
        assert!(((t.1 - s.1).atan2(t.0 - s.0).to_degrees() - 45.0).abs() < 1e-3);
        // Distance from the old diagonal (through (0, 10), normal (-d, d)) is 2 mm.
        let dist = s.0 * -d + (s.1 - 10.0) * d;
        assert!((dist - 2.0).abs() < 1e-3, "moved 2 mm across: {dist}");
    }

    #[test]
    fn pad_end_keeps_its_point_and_gets_a_45_degree_joint() {
        // The first segment starts on a pad at the origin. Moved 2 mm up, it leaves the pad at 45 degrees.
        let pts = [p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0)];
        let mv = move_track_segment(&pts, 0, p(0.0, 2.0)).expect("moves");
        assert_eq!(pts_mm(&mv.points), vec![(0.0, 0.0), (2.0, 2.0), (10.0, 2.0), (10.0, 10.0)]);
        assert_eq!(mv.points[0], pts[0], "the pad end stays");
        assert_eq!(mv.seg, 1, "the moved segment is the joint's successor");
        // The pad corner stays; the far corner (10, 0) is re-intersected at (10, 2).
        assert_eq!(mv.replaced, vec![(p(10.0, 0.0), p(10.0, 2.0))]);
    }

    #[test]
    fn last_segment_on_a_pad_keeps_the_pad_end() {
        // The last segment ends on a pad at (10, 10); it moves 1 mm left.
        let pts = [p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0)];
        let mv = move_track_segment(&pts, 1, p(-1.0, 0.0)).expect("moves");
        assert_eq!(pts_mm(&mv.points), vec![(0.0, 0.0), (9.0, 0.0), (9.0, 9.0), (10.0, 10.0)]);
        assert_eq!(*mv.points.last().unwrap(), pts[2]);
    }

    #[test]
    fn a_two_point_track_moves_with_a_joint_at_each_pad() {
        let pts = [p(0.0, 0.0), p(10.0, 0.0)];
        let mv = move_track_segment(&pts, 0, p(0.0, 2.0)).expect("moves");
        assert_eq!(pts_mm(&mv.points), vec![(0.0, 0.0), (2.0, 2.0), (8.0, 2.0), (10.0, 0.0)]);
        assert_eq!(mv.seg, 1);
    }

    #[test]
    fn parallel_neighbours_insert_a_45_degree_joint() {
        // A straight run: the middle segment moves 5 mm up. The neighbours can't reach the moved line, so
        // 45-degree joints leave the old corners.
        let pts = [p(0.0, 0.0), p(10.0, 0.0), p(20.0, 0.0)];
        let mv = move_track_segment(&pts, 1, p(0.0, 5.0)).expect("moves");
        assert_eq!(pts_mm(&mv.points), vec![(0.0, 0.0), (10.0, 0.0), (15.0, 5.0), (20.0, 0.0)]);
    }

    #[test]
    fn a_missing_or_empty_segment_does_not_move() {
        let pts = [p(0.0, 0.0), p(10.0, 0.0)];
        assert!(move_track_segment(&pts, 1, p(0.0, 1.0)).is_none());
        assert!(move_track_segment(&pts, 0, p(3.0, 0.0)).is_none(), "a move along the segment is no move");
        assert!(move_track_segment(&pts, 0, p(0.0, 0.0)).is_none());
    }

    #[test]
    fn a_touching_track_and_a_via_follow_the_replaced_corner() {
        // Track 0 (net 1): a Z whose vertical middle segment moves 2 mm right. Its corners at (10, 0) and
        // (10, 10) are re-intersected at (12, 0) and (12, 10).
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (20.0, 10.0)], 1);
        // Track 1 (net 1) ends at the corner (10, 0); track 2 (net 2) ends there too and must stay.
        track(&mut pcb, Layer::Top, &[(10.0, 0.0), (10.0, -5.0)], 1);
        track(&mut pcb, Layer::Top, &[(10.0, 0.0), (10.0, -7.0)], 2);
        // A via of net 1 sits on the corner (10, 10).
        pcb.vias.push(Via {
            pos: p(10.0, 10.0),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: NetId(1),
            ..Default::default()
        });
        let at = drag_track_segment(&mut pcb, 0, 1, p(2.0, 0.0)).expect("moves");
        assert_eq!(at, 1);
        assert_eq!(pts_mm(&pcb.tracks[0].points), vec![(0.0, 0.0), (12.0, 0.0), (12.0, 10.0), (20.0, 10.0)]);
        assert_eq!(pts_mm(&pcb.tracks[1].points), vec![(12.0, 0.0), (10.0, -5.0)], "the same-net track follows");
        assert_eq!(pts_mm(&pcb.tracks[2].points), vec![(10.0, 0.0), (10.0, -7.0)], "another net stays");
        assert_eq!(pts_mm(&[pcb.vias[0].pos]), vec![(12.0, 10.0)], "the same-net via follows");
    }

    #[test]
    fn a_track_end_on_a_pad_is_not_moved() {
        // The pad end (0, 0) is not a replaced vertex, so a track ending on it keeps its point.
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], 1);
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (-5.0, 0.0)], 1);
        drag_track_segment(&mut pcb, 0, 0, p(0.0, 2.0)).expect("moves");
        assert_eq!(pts_mm(&pcb.tracks[1].points), vec![(0.0, 0.0), (-5.0, 0.0)]);
    }

    #[test]
    fn graphic_line_chain_stays_connected() {
        // L0 (top overlay) runs right; L1 starts where L0 ends and goes up; L2 is on another layer and
        // touches L0's start, so it must not move.
        let mut pcb = Pcb::default();
        let line = |a: (f64, f64), b: (f64, f64), layer: Layer| BoardLine {
            locked: false,
            layer,
            a: p(a.0, a.1),
            b: p(b.0, b.1),
            width: Nm::from_mm(0.15),
        };
        pcb.lines.push(line((0.0, 0.0), (10.0, 0.0), Layer::TopOverlay));
        pcb.lines.push(line((10.0, 0.0), (10.0, 5.0), Layer::TopOverlay));
        pcb.lines.push(line((0.0, 0.0), (0.0, 4.0), Layer::BottomOverlay));
        assert!(drag_line(&mut pcb, 0, p(0.0, 2.0)));
        assert_eq!((pcb.lines[0].a, pcb.lines[0].b), (p(0.0, 2.0), p(10.0, 2.0)));
        assert_eq!(pcb.lines[1].a, pcb.lines[0].b, "the chain stays connected");
        assert_eq!(pcb.lines[1].b, p(10.0, 5.0), "the far end of the follower stays");
        assert_eq!(pcb.lines[2].a, p(0.0, 0.0), "another layer is not touched");
        // A move along the line is no move.
        assert!(!drag_line(&mut pcb, 0, p(3.0, 0.0)));
    }

    #[test]
    fn a_line_end_within_a_micron_is_treated_as_touching() {
        let mut pcb = Pcb::default();
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::TopOverlay,
            a: p(0.0, 0.0),
            b: p(10.0, 0.0),
            width: Nm::from_mm(0.15),
        });
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::TopOverlay,
            a: [Nm(10_000_500), Nm::ZERO],
            b: p(10.0, 5.0),
            width: Nm::from_mm(0.15),
        });
        assert!(drag_line(&mut pcb, 0, p(0.0, 1.0)));
        assert_eq!(pcb.lines[1].a, pcb.lines[0].b);
    }
}
