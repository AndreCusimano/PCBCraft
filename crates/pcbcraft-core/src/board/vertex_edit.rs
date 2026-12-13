//! Vertex edits of board tracks and board lines: move one vertex, or split a segment at a point.
//!
//! A track vertex is a point of `Track.points`; the two segments that share it move together because they
//! are one polyline. Same-net tracks of the same layer whose end sits on the old vertex (within 1 um) follow
//! it, and same-net vias there too, so the connections stay. Board lines are separate objects: every line
//! on the same layer with an end on the old point follows. The geometry is free (no angle is kept), as the
//! user asked for explicit vertex edits.
//!
//! All functions work on whole nanometres; the editor passes snapped points.

use crate::model::{BoardLine, NetId, Pcb};
use crate::units::{Nm, Pt};

/// Touching tolerance in nanometres (1 um).
const TOUCH_NM: i64 = 1000;
/// Geometry tolerance in millimetres (1 nm).
const EPS: f64 = 1e-6;

/// One editable vertex: point `k` of track `track`, or one end of board line `line` (`end_b` = the `b` end).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vertex {
    Track { track: usize, k: usize },
    Line { line: usize, end_b: bool },
}

/// True when two board points lie within the touching tolerance of each other.
pub fn touches(a: Pt, b: Pt) -> bool {
    (a[0].0 - b[0].0).abs() <= TOUCH_NM && (a[1].0 - b[1].0).abs() <= TOUCH_NM
}

/// Position of `v` on `pcb`, None when it doesn't exist.
pub fn pos(pcb: &Pcb, v: Vertex) -> Option<Pt> {
    match v {
        Vertex::Track { track, k } => pcb.tracks.get(track)?.points.get(k).copied(),
        Vertex::Line { line, end_b } => pcb.lines.get(line).map(|l| if end_b { l.b } else { l.a }),
    }
}

/// Removes the duplicate points a move left next to vertex `k`. Returns the index of that vertex afterwards,
/// None when fewer than two points remain (the track would be a point).
fn collapse(pts: &mut Vec<Pt>, k: usize) -> Option<usize> {
    let mut k = k;
    if k > 0 && pts[k - 1] == pts[k] {
        pts.remove(k);
        k -= 1;
    }
    if k + 1 < pts.len() && pts[k + 1] == pts[k] {
        pts.remove(k + 1);
    }
    (pts.len() >= 2).then_some(k)
}

/// Moves vertex `k` of track `track` to `to`. Same-net tracks on the same layer whose end sits on the old
/// vertex, and same-net vias there, follow. Returns the new index of the vertex, None when nothing moves
/// (no such vertex, same point, or the track would collapse).
pub fn move_track_vertex(pcb: &mut Pcb, track: usize, k: usize, to: Pt) -> Option<usize> {
    let t = pcb.tracks.get(track)?;
    if t.points.len() < 2 || k >= t.points.len() {
        return None;
    }
    let old = t.points[k];
    if old == to {
        return None;
    }
    let (layer, net) = (t.layer, t.net);
    let mut pts = t.points.clone();
    pts[k] = to;
    let idx = collapse(&mut pts, k)?;
    pcb.tracks[track].points = pts;
    if net != NetId::NONE {
        for (ti, o) in pcb.tracks.iter_mut().enumerate() {
            if ti == track || o.net != net || o.layer != layer || o.points.len() < 2 {
                continue;
            }
            let last = o.points.len() - 1;
            if touches(o.points[0], old) {
                o.points[0] = to;
            }
            if touches(o.points[last], old) {
                o.points[last] = to;
            }
            o.points.dedup();
        }
        for v in pcb.vias.iter_mut().filter(|v| v.net == net && touches(v.pos, old)) {
            v.pos = to;
        }
    }
    Some(idx)
}

/// Moves one end of board line `line` to `to`. Every other line on the same layer with an end on the old
/// point moves that end too. False when the line doesn't exist or the end is already there.
pub fn move_line_vertex(pcb: &mut Pcb, line: usize, end_b: bool, to: Pt) -> bool {
    let Some(l) = pcb.lines.get(line) else { return false };
    let old = if end_b { l.b } else { l.a };
    if old == to {
        return false;
    }
    let layer = l.layer;
    for (j, o) in pcb.lines.iter_mut().enumerate() {
        if o.layer != layer {
            continue;
        }
        if j == line {
            if end_b {
                o.b = to;
            } else {
                o.a = to;
            }
            continue;
        }
        for p in [&mut o.a, &mut o.b] {
            if touches(*p, old) {
                *p = to;
            }
        }
    }
    true
}

/// The point of segment `a`-`b` nearest to `p`, when it lies strictly inside the segment (not within 1 um of
/// an end). None for a segment without length or a point beyond its ends.
pub fn split_point(a: Pt, b: Pt, p: Pt) -> Option<Pt> {
    let m = |q: Pt| [q[0].mm64(), q[1].mm64()];
    let (a, b, p) = (m(a), m(b), m(p));
    let e = [b[0] - a[0], b[1] - a[1]];
    let l2 = e[0] * e[0] + e[1] * e[1];
    if l2 < EPS * EPS {
        return None;
    }
    let t = ((p[0] - a[0]) * e[0] + (p[1] - a[1]) * e[1]) / l2;
    if t <= 0.0 || t >= 1.0 {
        return None;
    }
    let at = [Nm::from_mm(a[0] + e[0] * t), Nm::from_mm(a[1] + e[1] * t)];
    let (a, b) = ([Nm::from_mm(a[0]), Nm::from_mm(a[1])], [Nm::from_mm(b[0]), Nm::from_mm(b[1])]);
    (!touches(at, a) && !touches(at, b)).then_some(at)
}

/// Splits segment `seg` of track `track` at the point of it nearest to `p`: the track gains a vertex there.
/// Returns the index of the new vertex (`seg + 1`), None when the point is not inside the segment.
pub fn split_track_segment(pcb: &mut Pcb, track: usize, seg: usize, p: Pt) -> Option<usize> {
    let t = pcb.tracks.get(track)?;
    let at = split_point(*t.points.get(seg)?, *t.points.get(seg + 1)?, p)?;
    pcb.tracks[track].points.insert(seg + 1, at);
    Some(seg + 1)
}

/// Splits board line `idx` at the point of it nearest to `p` into two lines sharing that point. The first
/// half keeps index `idx` (its `b` end is the shared point); the second is appended. Returns the index of
/// the second half.
pub fn split_line(pcb: &mut Pcb, idx: usize, p: Pt) -> Option<usize> {
    let l = pcb.lines.get(idx)?.clone();
    let at = split_point(l.a, l.b, p)?;
    pcb.lines[idx].b = at;
    pcb.lines.push(BoardLine {
        locked: false,
        layer: l.layer,
        a: at,
        b: l.b,
        width: l.width,
    });
    Some(pcb.lines.len() - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Layer, Track, Via};

    fn p(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn pts_mm(pts: &[Pt]) -> Vec<(f64, f64)> {
        pts.iter()
            .map(|q| ((q[0].mm64() * 1e4).round() / 1e4, (q[1].mm64() * 1e4).round() / 1e4))
            .collect()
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

    fn line(pcb: &mut Pcb, layer: Layer, a: (f64, f64), b: (f64, f64)) {
        pcb.lines.push(BoardLine {
            locked: false,
            layer,
            a: p(a.0, a.1),
            b: p(b.0, b.1),
            width: Nm::from_mm(0.15),
        });
    }

    #[test]
    fn move_the_middle_vertex_of_a_three_point_track() {
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], 1);
        assert_eq!(move_track_vertex(&mut pcb, 0, 1, p(12.0, 2.0)), Some(1));
        assert_eq!(pts_mm(&pcb.tracks[0].points), vec![(0.0, 0.0), (12.0, 2.0), (10.0, 10.0)]);
        // Moving onto the same point is no move.
        assert_eq!(move_track_vertex(&mut pcb, 0, 1, p(12.0, 2.0)), None);
    }

    #[test]
    fn a_vertex_shared_with_a_same_net_end_takes_that_end_along() {
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], 1);
        // Same net, same layer, starts on the vertex (10, 0): it follows.
        track(&mut pcb, Layer::Top, &[(10.0, 0.0), (20.0, 0.0)], 1);
        // Another net on the same vertex stays.
        track(&mut pcb, Layer::Top, &[(10.0, 0.0), (10.0, -7.0)], 2);
        // Same net on another layer stays.
        track(&mut pcb, Layer::Bottom, &[(10.0, 0.0), (10.0, -9.0)], 1);
        // A same-net via on the vertex follows; one elsewhere stays.
        pcb.vias.push(Via {
            pos: p(10.0, 0.0),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: NetId(1),
            ..Default::default()
        });
        pcb.vias.push(Via {
            pos: p(5.0, 5.0),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: NetId(1),
            ..Default::default()
        });
        assert_eq!(move_track_vertex(&mut pcb, 0, 1, p(11.0, 1.0)), Some(1));
        assert_eq!(pts_mm(&pcb.tracks[0].points), vec![(0.0, 0.0), (11.0, 1.0), (10.0, 10.0)]);
        assert_eq!(pts_mm(&pcb.tracks[1].points), vec![(11.0, 1.0), (20.0, 0.0)], "same-net end follows");
        assert_eq!(pts_mm(&pcb.tracks[2].points), vec![(10.0, 0.0), (10.0, -7.0)], "other net stays");
        assert_eq!(pts_mm(&pcb.tracks[3].points), vec![(10.0, 0.0), (10.0, -9.0)], "other layer stays");
        assert_eq!(pcb.vias[0].pos, p(11.0, 1.0), "same-net via follows");
        assert_eq!(pcb.vias[1].pos, p(5.0, 5.0), "via elsewhere stays");
    }

    #[test]
    fn a_vertex_dragged_onto_its_neighbour_collapses_it() {
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], 0);
        // The middle vertex moves onto the last point: the duplicate goes, the moved vertex is the last one.
        assert_eq!(move_track_vertex(&mut pcb, 0, 1, p(10.0, 10.0)), Some(1));
        assert_eq!(pts_mm(&pcb.tracks[0].points), vec![(0.0, 0.0), (10.0, 10.0)]);
        // A two-point track cannot collapse into a point: no move.
        assert_eq!(move_track_vertex(&mut pcb, 0, 0, p(10.0, 10.0)), None);
        assert_eq!(pcb.tracks[0].points.len(), 2);
    }

    #[test]
    fn a_track_end_on_a_pad_detaches_when_dragged() {
        // The first point is the pad end; moving it is an explicit edit and the track keeps the new point.
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (10.0, 0.0)], 1);
        assert_eq!(move_track_vertex(&mut pcb, 0, 0, p(0.0, 2.0)), Some(0));
        assert_eq!(pts_mm(&pcb.tracks[0].points), vec![(0.0, 2.0), (10.0, 0.0)]);
    }

    #[test]
    fn split_a_segment_at_a_point() {
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], 1);
        // Near the middle of the first segment: the point is projected onto it.
        assert_eq!(split_track_segment(&mut pcb, 0, 0, p(4.0, 0.3)), Some(1));
        assert_eq!(pts_mm(&pcb.tracks[0].points), vec![(0.0, 0.0), (4.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);
        // The ends are not split points.
        assert_eq!(split_track_segment(&mut pcb, 0, 0, p(0.0, 0.0)), None);
        assert_eq!(split_track_segment(&mut pcb, 0, 2, p(10.0, 5.0)), Some(3), "the last segment splits too");
        // A point beyond the segment's ends is not inside it.
        assert_eq!(split_track_segment(&mut pcb, 0, 1, p(10.0, 30.0)), None);
        assert_eq!(pcb.tracks[0].points.len(), 5);
    }

    #[test]
    fn the_split_point_is_the_projection() {
        // Diagonal segment: the point (5, 0) projects onto (2.5, 2.5).
        let s = split_point(p(0.0, 0.0), p(5.0, 5.0), p(5.0, 0.0)).expect("inside");
        assert_eq!(pts_mm(&[s]), vec![(2.5, 2.5)]);
        assert!(split_point(p(1.0, 1.0), p(1.0, 1.0), p(1.0, 1.0)).is_none(), "no length");
    }

    #[test]
    fn a_line_end_moves_with_the_same_layer_chain() {
        let mut pcb = Pcb::default();
        line(&mut pcb, Layer::TopOverlay, (0.0, 0.0), (10.0, 0.0));
        line(&mut pcb, Layer::TopOverlay, (10.0, 0.0), (10.0, 5.0));
        // Another layer touches the same point: it stays.
        line(&mut pcb, Layer::BottomOverlay, (10.0, 0.0), (20.0, 0.0));
        assert!(move_line_vertex(&mut pcb, 0, true, p(12.0, 1.0)));
        assert_eq!(pts_mm(&[pcb.lines[0].a, pcb.lines[0].b]), vec![(0.0, 0.0), (12.0, 1.0)]);
        assert_eq!(pts_mm(&[pcb.lines[1].a, pcb.lines[1].b]), vec![(12.0, 1.0), (10.0, 5.0)]);
        assert_eq!(pcb.lines[2].a, p(10.0, 0.0), "another layer is not touched");
        // The a end of line 1 moves the same way.
        assert!(move_line_vertex(&mut pcb, 1, false, p(13.0, 2.0)));
        assert_eq!(pcb.lines[0].b, p(13.0, 2.0));
        assert_eq!(pcb.lines[1].a, p(13.0, 2.0));
        assert!(!move_line_vertex(&mut pcb, 1, false, p(13.0, 2.0)), "already there");
    }

    #[test]
    fn split_a_board_line_into_two_sharing_the_point() {
        let mut pcb = Pcb::default();
        line(&mut pcb, Layer::TopOverlay, (0.0, 0.0), (10.0, 0.0));
        assert_eq!(split_line(&mut pcb, 0, p(3.0, 0.4)), Some(1));
        assert_eq!(pts_mm(&[pcb.lines[0].a, pcb.lines[0].b]), vec![(0.0, 0.0), (3.0, 0.0)]);
        assert_eq!(pts_mm(&[pcb.lines[1].a, pcb.lines[1].b]), vec![(3.0, 0.0), (10.0, 0.0)]);
        assert_eq!(pcb.lines[1].layer, Layer::TopOverlay);
        assert_eq!(pcb.lines[1].width, pcb.lines[0].width);
        assert!(split_line(&mut pcb, 0, p(0.0, 0.0)).is_none(), "an end is not a split point");
        assert!(split_line(&mut pcb, 9, p(1.0, 0.0)).is_none(), "no such line");
    }
}
