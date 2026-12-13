//! Router modes: the names and the Shift+R cycle of `RouterMode`, the names of the corner
//! styles, and `route_with_mode`, the entry point the Route tool and the MCP tools use to plan one
//! connection in a mode. Push is not in this file yet: it needs the shove (`route::shove2`), and
//! until that is wired `route_with_mode` returns an error for it and the tool shoves a straight line.

use super::{find_path, walk, CornerStyle, RouteRequest, RouteResult, RouterMode};
use crate::model::{Pcb, Track};
use crate::units::Nm;

impl RouterMode {
    /// Every mode, in the order Shift+R cycles them.
    pub const ALL: [RouterMode; 4] = [RouterMode::Ignore, RouterMode::Walkaround, RouterMode::Push, RouterMode::Hug];

    /// The mode after this one (Shift+R): Ignore, Walkaround, Push, Hug, then Ignore again.
    pub fn next(self) -> RouterMode {
        match self {
            RouterMode::Ignore => RouterMode::Walkaround,
            RouterMode::Walkaround => RouterMode::Push,
            RouterMode::Push => RouterMode::Hug,
            RouterMode::Hug => RouterMode::Ignore,
        }
    }

    /// Short name for the hint, the Properties panel and the MCP tools.
    pub fn name(self) -> &'static str {
        match self {
            RouterMode::Ignore => "ignore",
            RouterMode::Walkaround => "walkaround",
            RouterMode::Push => "push",
            RouterMode::Hug => "hug",
        }
    }

    pub fn from_name(s: &str) -> Option<RouterMode> {
        match s.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
            "ignore" | "ignore_obstacles" | "ignore_obstacle" => Some(RouterMode::Ignore),
            "walkaround" | "walk" => Some(RouterMode::Walkaround),
            "push" | "shove" | "push_and_shove" => Some(RouterMode::Push),
            "hug" => Some(RouterMode::Hug),
            _ => None,
        }
    }
}

impl CornerStyle {
    /// Name used by the MCP tools and the Properties panel.
    pub fn name(self) -> &'static str {
        match self {
            CornerStyle::Diagonal45 => "45",
            CornerStyle::Orthogonal90 => "90",
            CornerStyle::Any => "any",
            CornerStyle::Arc45 => "arc45",
            CornerStyle::ArcAny => "arcany",
        }
    }

    pub fn from_name(s: &str) -> Option<CornerStyle> {
        match s.trim().to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
            "45" | "diagonal45" | "diagonal" => Some(CornerStyle::Diagonal45),
            "90" | "orthogonal90" | "orthogonal" => Some(CornerStyle::Orthogonal90),
            "any" => Some(CornerStyle::Any),
            "arc45" => Some(CornerStyle::Arc45),
            "arcany" | "arc_any" => Some(CornerStyle::ArcAny),
            _ => None,
        }
    }
}

/// Plans the connection of `req` in `mode`. Walkaround is `find_path`; Hug is `find_path` pulled
/// tight; Ignore is one straight line on the start layer that ignores every obstacle (DRC flags the
/// result). Push is not available here yet (see the module doc) and returns an error.
pub fn route_with_mode(pcb: &Pcb, req: &RouteRequest, mode: RouterMode) -> Result<RouteResult, String> {
    match mode {
        RouterMode::Walkaround => find_path(pcb, req).ok_or_else(no_path),
        RouterMode::Hug => find_path(pcb, req).map(|r| walk::hug(pcb, req, r)).ok_or_else(no_path),
        RouterMode::Ignore => straight(req),
        // The tool commits Push results with shove (`shove_insert`, the shove2 engine), which
        // pushes other nets out of the way of this line.
        RouterMode::Push => straight(req),
    }
}

fn no_path() -> String {
    "no path within the search limits".into()
}

/// The corner of the straight way from `a` to `b` (mm) in a corner style: none for any angle or a
/// line already at the style's angles, the L corner for 90°, else the 45° corner (diagonal first).
pub fn straight_corner(a: [f64; 2], b: [f64; 2], style: CornerStyle) -> Option<[f64; 2]> {
    corner_point(a, b, style, false)
}

/// The corner of the way from `from` to `to` (any order of the axes, mm) in a corner style, with the
/// Space toggle `flipped` choosing the other of the two ways round a diagonal:
///
/// * 90° (`Orthogonal90`): not flipped runs along x first, then y (the corner is `[to.x, from.y]`);
///   flipped runs along y first (`[from.x, to.y]`).
/// * 45° (`Diagonal45`, `Arc45`): not flipped takes the 45° part first from `from`, then the straight
///   part into `to`; flipped runs the straight part first and takes the 45° part last, into `to`.
///
/// None when the way needs no corner: `Any`/`ArcAny`, a way already on the style's angles, or the two
/// points on one axis or one 45° line.
pub fn corner_point(from: [f64; 2], to: [f64; 2], style: CornerStyle, flipped: bool) -> Option<[f64; 2]> {
    const EPS: f64 = 1e-4;
    let d = [to[0] - from[0], to[1] - from[1]];
    match style {
        CornerStyle::Any | CornerStyle::ArcAny => None,
        CornerStyle::Orthogonal90 => {
            if d[0].abs() <= EPS || d[1].abs() <= EPS {
                return None;
            }
            Some(if flipped { [from[0], to[1]] } else { [to[0], from[1]] })
        }
        CornerStyle::Diagonal45 | CornerStyle::Arc45 => {
            if d[0].abs() < EPS || d[1].abs() < EPS || (d[0].abs() - d[1].abs()).abs() < EPS {
                return None;
            }
            let m = d[0].abs().min(d[1].abs());
            let (sx, sy) = (d[0].signum(), d[1].signum());
            Some(if !flipped {
                // 45° first from `from`, then straight along the longer axis into `to`.
                [from[0] + sx * m, from[1] + sy * m]
            } else if d[0].abs() > d[1].abs() {
                // Straight along x first, then 45° into `to`.
                [to[0] - sx * m, from[1]]
            } else {
                // Straight along y first, then 45° into `to`.
                [from[0], to[1] - sy * m]
            })
        }
    }
}

/// Ignore: one straight way on the start layer, with no obstacle test.
fn straight(req: &RouteRequest) -> Result<RouteResult, String> {
    if !req.end_layers.contains(&req.start_layer) {
        return Err("the end is not on the start layer (Ignore obstacles routes on one layer)".into());
    }
    if req.start == req.end {
        return Err("the start and the end are the same point".into());
    }
    let (a, b) = ([req.start[0].mm64(), req.start[1].mm64()], [req.end[0].mm64(), req.end[1].mm64()]);
    let mut points = vec![req.start];
    if let Some(c) = straight_corner(a, b, req.corners) {
        points.push([Nm::from_mm(c[0]), Nm::from_mm(c[1])]);
    }
    points.push(req.end);
    let length_mm: f64 = points
        .windows(2)
        .map(|w| (w[1][0].mm64() - w[0][0].mm64()).hypot(w[1][1].mm64() - w[0][1].mm64()))
        .sum();
    Ok(RouteResult {
        tracks: vec![Track {
            locked: false,
            layer: req.start_layer,
            width: req.width,
            points,
            net: req.net,
        }],
        vias: vec![],
        arcs: vec![],
        length_mm,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Layer, NetClass};
    use crate::route::request_for;
    use crate::units::Pt;

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn pt(x: f64, y: f64) -> Pt {
        [mm(x), mm(y)]
    }

    #[test]
    fn mode_cycle_visits_all_four_and_comes_back() {
        let mut m = RouterMode::Walkaround;
        let mut seen = vec![];
        for _ in 0..4 {
            m = m.next();
            seen.push(m);
        }
        assert_eq!(seen, vec![RouterMode::Push, RouterMode::Hug, RouterMode::Ignore, RouterMode::Walkaround]);
        assert_eq!(RouterMode::ALL.len(), 4);
        assert_eq!(RouterMode::from_name("Ignore-Obstacles"), Some(RouterMode::Ignore));
        assert_eq!(RouterMode::from_name("hug"), Some(RouterMode::Hug));
        assert_eq!(RouterMode::from_name("nope"), None);
        for m in RouterMode::ALL {
            assert_eq!(RouterMode::from_name(m.name()), Some(m));
        }
    }

    #[test]
    fn corner_style_names_round_trip() {
        for c in [
            CornerStyle::Diagonal45,
            CornerStyle::Orthogonal90,
            CornerStyle::Any,
            CornerStyle::Arc45,
            CornerStyle::ArcAny,
        ] {
            assert_eq!(CornerStyle::from_name(c.name()), Some(c));
        }
        assert_eq!(CornerStyle::from_name("sideways"), None);
    }

    #[test]
    fn straight_corners_follow_the_style() {
        let (a, b) = ([0.0, 0.0], [3.0, 1.0]);
        assert_eq!(straight_corner(a, b, CornerStyle::Diagonal45), Some([1.0, 1.0]));
        assert_eq!(straight_corner(a, b, CornerStyle::Orthogonal90), Some([3.0, 0.0]));
        assert_eq!(straight_corner(a, b, CornerStyle::Any), None);
        assert_eq!(straight_corner(a, [2.0, 2.0], CornerStyle::Diagonal45), None, "already 45 degrees");
    }

    #[test]
    fn orthogonal_corner_in_every_quadrant_and_both_ways() {
        let a = [0.0, 0.0];
        // (target, corner not flipped: x first, corner flipped: y first) from the origin.
        let cases = [
            ([3.0, 2.0], [3.0, 0.0], [0.0, 2.0]),
            ([3.0, -2.0], [3.0, 0.0], [0.0, -2.0]),
            ([-3.0, 2.0], [-3.0, 0.0], [0.0, 2.0]),
            ([-3.0, -2.0], [-3.0, 0.0], [0.0, -2.0]),
        ];
        for (to, x_first, y_first) in cases {
            assert_eq!(corner_point(a, to, CornerStyle::Orthogonal90, false), Some(x_first), "to {to:?}");
            assert_eq!(corner_point(a, to, CornerStyle::Orthogonal90, true), Some(y_first), "to {to:?} flipped");
        }
        // Aligned points need no corner, flipped or not.
        assert_eq!(corner_point(a, [5.0, 0.0], CornerStyle::Orthogonal90, true), None);
        assert_eq!(corner_point(a, [0.0, -5.0], CornerStyle::Orthogonal90, false), None);
    }

    #[test]
    fn diagonal_corner_in_every_quadrant_and_both_ways() {
        let a = [0.0, 0.0];
        // (target, 45 first (not flipped), straight first (flipped)) for a 3 x 1 and a 1 x 3 way.
        let cases = [
            ([3.0, 1.0], [1.0, 1.0], [2.0, 0.0]),
            ([3.0, -1.0], [1.0, -1.0], [2.0, 0.0]),
            ([-3.0, 1.0], [-1.0, 1.0], [-2.0, 0.0]),
            ([-3.0, -1.0], [-1.0, -1.0], [-2.0, 0.0]),
            ([1.0, 3.0], [1.0, 1.0], [0.0, 2.0]),
            ([-1.0, 3.0], [-1.0, 1.0], [0.0, 2.0]),
            ([1.0, -3.0], [1.0, -1.0], [0.0, -2.0]),
            ([-1.0, -3.0], [-1.0, -1.0], [0.0, -2.0]),
        ];
        for (to, diag_first, straight_first) in cases {
            assert_eq!(corner_point(a, to, CornerStyle::Diagonal45, false), Some(diag_first), "to {to:?}");
            assert_eq!(corner_point(a, to, CornerStyle::Diagonal45, true), Some(straight_first), "to {to:?} flipped");
            assert_eq!(corner_point(a, to, CornerStyle::Arc45, true), Some(straight_first), "arc45 follows 45");
        }
        // The flipped way is two segments of 45 and straight, both reaching `to`: the corner is 45 from the
        // corner point to `to`.
        let c = corner_point(a, [3.0, 1.0], CornerStyle::Diagonal45, true).unwrap();
        assert!(((3.0 - c[0]) - (1.0 - c[1])).abs() < 1e-9, "the last piece is at 45 degrees");
        // Straight or 45 already: no corner.
        assert_eq!(corner_point(a, [2.0, 2.0], CornerStyle::Diagonal45, true), None);
        assert_eq!(corner_point(a, [4.0, 0.0], CornerStyle::Diagonal45, true), None);
        assert_eq!(corner_point(a, [3.0, 1.0], CornerStyle::Any, true), None);
    }

    #[test]
    fn push_gives_the_direct_line_for_the_shove_engine() {
        let mut pcb = Pcb::default();
        let n = pcb.add_net("N", NetClass::DEFAULT);
        let req = request_for(&pcb, n, pt(5.0, 5.0), Layer::Top, pt(20.0, 5.0), vec![Layer::Top]);
        let push = route_with_mode(&pcb, &req, RouterMode::Push).expect("push line");
        assert_eq!(push.tracks.len(), 1);
        assert_eq!(push.tracks[0].points.first(), Some(&req.start));
        assert!(route_with_mode(&pcb, &req, RouterMode::Walkaround).is_ok());
    }

    #[test]
    fn ignore_draws_a_straight_line_through_an_obstacle() {
        let mut pcb = Pcb::default();
        let n = pcb.add_net("N", NetClass::DEFAULT);
        let m = pcb.add_net("M", NetClass::DEFAULT);
        // A track of another net across the way: Ignore crosses it, Walkaround goes round.
        // The wall is on both copper layers, so the walkaround has to go round its end.
        for layer in [Layer::Top, Layer::Bottom] {
            pcb.tracks.push(Track {
                locked: false,
                layer,
                width: mm(0.25),
                points: vec![pt(12.0, 0.0), pt(12.0, 10.0)],
                net: m,
            });
        }
        let req = request_for(&pcb, n, pt(5.0, 5.0), Layer::Top, pt(20.0, 5.0), vec![Layer::Top]);
        let r = route_with_mode(&pcb, &req, RouterMode::Ignore).expect("a straight line");
        assert_eq!(r.tracks.len(), 1);
        assert!(r.vias.is_empty());
        assert_eq!(r.tracks[0].points, vec![req.start, req.end], "horizontal: no corner");
        assert!((r.length_mm - 15.0).abs() < 1e-6, "{}", r.length_mm);
        let walk = route_with_mode(&pcb, &req, RouterMode::Walkaround).expect("a path around");
        assert!(walk.length_mm > 15.0, "walkaround is longer: {}", walk.length_mm);
    }

    /// Smallest copper gap between the tracks `from..` (the new ones) and the other tracks, per layer.
    fn min_gap_to_others(q: &Pcb, from: usize, net: crate::model::NetId) -> Nm {
        use crate::board::geom2d::{distance, item_shape};
        use crate::model::BoardItem;
        let mut best = Nm(i64::MAX);
        for (t, tr) in q.tracks.iter().enumerate().filter(|(t, _)| *t >= from) {
            for s in 0..tr.points.len() - 1 {
                let a = item_shape(q, BoardItem::TrackSeg { track: t, seg: s }, tr.layer);
                for (o, other) in q.tracks.iter().enumerate().filter(|(_, x)| x.net != net && x.layer == tr.layer) {
                    for os in 0..other.points.len() - 1 {
                        let b = item_shape(q, BoardItem::TrackSeg { track: o, seg: os }, other.layer);
                        best = best.min(distance(&a, &b).0);
                    }
                }
            }
        }
        best
    }

    #[test]
    fn hug_is_no_longer_than_the_walk_and_keeps_its_clearance() {
        let mut pcb = Pcb::default();
        let n = pcb.add_net("N", NetClass::DEFAULT);
        let m = pcb.add_net("M", NetClass::DEFAULT);
        // Two walls of another net on both layers with a gap between them: the walk turns around their ends.
        for layer in [Layer::Top, Layer::Bottom] {
            pcb.tracks.push(Track {
                locked: false,
                layer,
                width: mm(0.25),
                points: vec![pt(12.0, 0.0), pt(12.0, 6.0)],
                net: m,
            });
            pcb.tracks.push(Track {
                locked: false,
                layer,
                width: mm(0.25),
                points: vec![pt(18.0, 9.0), pt(18.0, 20.0)],
                net: m,
            });
        }
        let req = request_for(&pcb, n, pt(5.0, 3.0), Layer::Top, pt(25.0, 15.0), vec![Layer::Top, Layer::Bottom]);
        let walk = route_with_mode(&pcb, &req, RouterMode::Walkaround).expect("walk");
        let hug = route_with_mode(&pcb, &req, RouterMode::Hug).expect("hug");
        assert!(hug.length_mm <= walk.length_mm + 1e-6, "hug {} walk {}", hug.length_mm, walk.length_mm);
        assert_eq!(hug.tracks.first().unwrap().points.first(), Some(&req.start));
        assert_eq!(hug.tracks.last().unwrap().points.last(), Some(&req.end));
        assert_eq!(hug.vias.len(), walk.vias.len(), "vias are kept");
        // Every corner of a hug track is at 45 degrees (the style of the request).
        for t in &hug.tracks {
            for w in t.points.windows(2) {
                let (dx, dy) = ((w[1][0].0 - w[0][0].0).abs(), (w[1][1].0 - w[0][1].0).abs());
                assert!(dx <= 2 || dy <= 2 || (dx - dy).abs() <= 2, "not 45 degrees: {w:?}");
            }
        }
        let mut q = pcb.clone();
        q.tracks.extend(hug.tracks.iter().cloned());
        let clearance = pcb.rules.clearance(&Default::default(), &Default::default());
        let gap = min_gap_to_others(&q, pcb.tracks.len(), n);
        assert!(gap >= clearance, "gap {} < clearance {}", gap.mm64(), clearance.mm64());
    }

    #[test]
    fn hug_tucks_a_detour_corner_onto_the_shorter_45_degree_way() {
        // An empty board (the board edge is at 0, so the way starts inside it): the detour
        // (10,10) - (10,13) - (20,13) is pulled to (10,10) - (13,13) - (20,13).
        let mut pcb = Pcb::default();
        let n = pcb.add_net("N", NetClass::DEFAULT);
        let req = request_for(&pcb, n, pt(10.0, 10.0), Layer::Top, pt(20.0, 13.0), vec![Layer::Top]);
        let detour = RouteResult {
            tracks: vec![Track {
                locked: false,
                layer: Layer::Top,
                width: mm(0.25),
                points: vec![pt(10.0, 10.0), pt(10.0, 13.0), pt(20.0, 13.0)],
                net: n,
            }],
            vias: vec![],
            arcs: vec![],
            length_mm: 13.0,
        };
        let hug = walk::hug(&pcb, &req, detour);
        let pts = &hug.tracks[0].points;
        assert_eq!(pts.len(), 3, "{pts:?}");
        // Two pivots give the same shortest way (13, 13) and (17, 10): either one is a 45° tuck.
        let p = (pts[1][0].mm64(), pts[1][1].mm64());
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
        assert!(near(p, (13.0, 13.0)) || near(p, (17.0, 10.0)), "the corner moved to a 45° pivot: {p:?}");
        assert!(
            hug.length_mm < 13.0 && (hug.length_mm - (3.0 * 2f64.sqrt() + 7.0)).abs() < 1e-3,
            "{}",
            hug.length_mm
        );
    }

    #[test]
    fn ignore_needs_the_end_on_the_start_layer() {
        let pcb = Pcb::default();
        let req = request_for(&pcb, crate::model::NetId::NONE, pt(5.0, 5.0), Layer::Top, pt(20.0, 5.0), vec![Layer::Bottom]);
        assert!(route_with_mode(&pcb, &req, RouterMode::Ignore).is_err());
    }
}
