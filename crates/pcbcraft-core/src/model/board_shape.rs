//! Board shape: the rounded rectangle (`outline: None`) or a closed polygon (`outline: Some`).
//! Geometry is exact integer nanometres. The drawing, DRC and Properties code ask these methods
//! instead of reading `board_w` / `board_h` as "the board".

use super::Pcb;
use crate::units::{Nm, Pt, NM_PER_MM};

/// Chords per 90 degree corner when the rounded rectangle is turned into a polygon.
const CORNER_SEGMENTS: usize = 8;

impl Pcb {
    /// False for a board with no board shape yet (`no_board`): nothing is the board then.
    pub fn has_board(&self) -> bool {
        !self.no_board
    }

    /// The board outline as a closed polygon, without a repeated closing point. A rounded
    /// rectangle is approximated with `CORNER_SEGMENTS` chords per corner; a square one gives 4 points.
    pub fn board_polygon(&self) -> Vec<Pt> {
        if self.no_board {
            return vec![];
        }
        match &self.outline {
            Some(poly) => poly.clone(),
            None => rounded_rect_polygon(self.board_w, self.board_h, self.corner),
        }
    }

    /// True when `p` is on the board (edges count as on it). The rounded rectangle is tested exactly.
    pub fn board_contains(&self, p: Pt) -> bool {
        if self.no_board {
            return false;
        }
        match &self.outline {
            Some(poly) => point_in_polygon(p, poly),
            None => rounded_rect_contains(self.board_w, self.board_h, self.corner, p),
        }
    }

    /// The board's bounding box as (smallest, largest) corner in nm: (0, 0)..(width, height) for the
    /// rectangle, the polygon's own bounds for a drawn outline (which need not start at the origin:
    /// a board cut from y = 20 mm up has its box from y = 20 mm). `None` for no board (`no_board`).
    pub fn board_bounds(&self) -> Option<(Pt, Pt)> {
        if self.no_board {
            return None;
        }
        match &self.outline {
            Some(poly) if !poly.is_empty() => {
                let mut lo = poly[0];
                let mut hi = poly[0];
                for q in poly {
                    lo = [lo[0].min(q[0]), lo[1].min(q[1])];
                    hi = [hi[0].max(q[0]), hi[1].max(q[1])];
                }
                Some((lo, hi))
            }
            _ => Some(([Nm::ZERO, Nm::ZERO], [self.board_w, self.board_h])),
        }
    }

    /// Width and height of the board: its bounds' size (largest minus smallest corner). Zero for no board.
    pub fn board_size(&self) -> (Nm, Nm) {
        match self.board_bounds() {
            Some((lo, hi)) => (hi[0] - lo[0], hi[1] - lo[1]),
            None => (Nm::ZERO, Nm::ZERO),
        }
    }

    /// The far corner of the board (largest x and largest y), NOT its size: the line y-up file
    /// formats flip around (`y_up = max_y - y`, so the board's bottom edge is y = 0 there, as it always
    /// was) and the largest coordinate a file has to hold. Zero for no board.
    pub fn board_max(&self) -> (Nm, Nm) {
        match self.board_bounds() {
            Some((_, hi)) => (hi[0], hi[1]),
            None => (Nm::ZERO, Nm::ZERO),
        }
    }

    /// The x a flipped (bottom side) view mirrors around: `x_flipped = flip_axis - x`, the board's
    /// smallest plus largest x, so the board stays where it is when the view flips. A board with no
    /// shape mirrors around `board_w`, as before.
    pub fn flip_axis(&self) -> Nm {
        match self.board_bounds() {
            Some((lo, hi)) => lo[0] + hi[0],
            None => self.board_w,
        }
    }

    /// Board area in square millimetres: width x height for the rectangle (as before polygons),
    /// the shoelace area for a polygon.
    pub fn board_area(&self) -> f32 {
        if self.no_board {
            return 0.0;
        }
        match &self.outline {
            Some(poly) => (signed_area2(poly).abs() as f64 / 2.0 / (NM_PER_MM * NM_PER_MM)) as f32,
            None => self.board_w.mm() * self.board_h.mm(),
        }
    }

    /// Replaces the shape with `poly` (at least 3 corners, all x and y >= 0, no crossing edges).
    /// The board's width and height become the polygon's extent. On error nothing changes.
    pub fn set_outline(&mut self, poly: Vec<Pt>) -> Result<(), String> {
        let poly = clean(poly);
        if poly.len() < 3 {
            return Err("A board shape needs at least 3 corners".into());
        }
        if poly.iter().any(|q| q[0] < Nm::ZERO || q[1] < Nm::ZERO) {
            return Err("Board shape corners must not be negative (keep the shape at x and y >= 0)".into());
        }
        if signed_area2(&poly) == 0 {
            return Err("The board shape has no area: its corners lie on one line".into());
        }
        if self_intersects(&poly) {
            return Err("The board shape crosses itself: move the corners so no two edges cross".into());
        }
        let (w, h) = extent(&poly);
        self.outline = Some(poly);
        self.no_board = false;
        self.board_w = w;
        self.board_h = h;
        Ok(())
    }

    /// Back to the rectangle. `board_w` and `board_h` keep their values (the polygon's extent).
    pub fn reset_outline_rect(&mut self) {
        self.outline = None;
        self.no_board = false;
    }
}

/// Joins the pieces of a contour end to end: `parts` are polylines (a line is two points, an arc its
/// sampled points). The chain starts at the first piece and grows at its end, reversing pieces as needed;
/// its ends must meet within `CHAIN_TOL` (1 um). Returns the corners without the repeated closing point.
/// Refused when the pieces do not form one closed loop (open chain, branches or separate loops).
pub fn closed_loop_from_pieces(parts: Vec<Vec<Pt>>) -> Result<Vec<Pt>, String> {
    let mut rest: Vec<Vec<Pt>> = parts.into_iter().filter(|p| p.len() >= 2).collect();
    if rest.is_empty() {
        return Err("Select the lines and arcs of the board shape first".into());
    }
    let mut chain = rest.remove(0);
    let near = |a: Pt, b: Pt| (v(a[0]) - v(b[0])).abs() <= CHAIN_TOL as i128 && (v(a[1]) - v(b[1])).abs() <= CHAIN_TOL as i128;
    'grow: while !rest.is_empty() {
        let end = *chain.last().unwrap_or(&chain[0]);
        for i in 0..rest.len() {
            if near(rest[i][0], end) {
                let piece = rest.remove(i);
                chain.extend(piece.into_iter().skip(1));
                continue 'grow;
            }
            if near(*rest[i].last().unwrap(), end) {
                let mut piece = rest.remove(i);
                piece.reverse();
                chain.extend(piece.into_iter().skip(1));
                continue 'grow;
            }
        }
        break;
    }
    if !rest.is_empty() {
        return Err(format!(
            "The selected lines and arcs do not form one closed loop ({} piece(s) are not joined to it)",
            rest.len()
        ));
    }
    let first = chain[0];
    let last = *chain.last().unwrap();
    if !near(first, last) {
        return Err("The selected lines and arcs do not close into a loop: the chain ends in an open gap".into());
    }
    chain.pop();
    let poly = clean(chain);
    if poly.len() < 3 {
        return Err("A board shape needs at least 3 corners".into());
    }
    Ok(poly)
}

/// Points along an arc of a board arc (centre, radius, start and end angle in degrees, counter-clockwise),
/// one point per 3 degrees at least four: the arc as a chain for `closed_loop_from_pieces`.
pub fn arc_points(center: Pt, radius: Nm, start_deg: f32, end_deg: f32) -> Vec<Pt> {
    let sweep = (end_deg - start_deg) as f64;
    let steps = ((sweep.abs() / 3.0).ceil() as usize).max(4);
    (0..=steps)
        .map(|i| {
            let a = (start_deg as f64 + sweep * i as f64 / steps as f64).to_radians();
            let r = radius.0 as f64;
            [Nm(center[0].0 + (r * a.cos()).round() as i64), Nm(center[1].0 + (r * a.sin()).round() as i64)]
        })
        .collect()
}

/// Tolerance for two pieces of a contour to meet: 1 um.
const CHAIN_TOL: i64 = 1_000;

fn extent(poly: &[Pt]) -> (Nm, Nm) {
    poly.iter().fold((Nm::ZERO, Nm::ZERO), |(w, h), q| (w.max(q[0]), h.max(q[1])))
}

/// Drops repeated corners (next to each other, and the closing one that repeats the first).
fn clean(mut poly: Vec<Pt>) -> Vec<Pt> {
    poly.dedup();
    while poly.len() > 1 && poly.first() == poly.last() {
        poly.pop();
    }
    poly
}

fn v(n: Nm) -> i128 {
    n.0 as i128
}

/// Twice the signed area in nm^2 (positive when the corners run counter-clockwise in y-up terms).
fn signed_area2(poly: &[Pt]) -> i128 {
    let n = poly.len();
    (0..n)
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            v(a[0]) * v(b[1]) - v(b[0]) * v(a[1])
        })
        .sum()
}

fn cross(o: Pt, a: Pt, b: Pt) -> i128 {
    (v(a[0]) - v(o[0])) * (v(b[1]) - v(o[1])) - (v(a[1]) - v(o[1])) * (v(b[0]) - v(o[0]))
}

/// `p` lies on the segment `a`-`b`, given that it is collinear with it.
fn on_segment(p: Pt, a: Pt, b: Pt) -> bool {
    v(p[0]) >= v(a[0]).min(v(b[0])) && v(p[0]) <= v(a[0]).max(v(b[0])) && v(p[1]) >= v(a[1]).min(v(b[1])) && v(p[1]) <= v(a[1]).max(v(b[1]))
}

/// Segments `a`-`b` and `c`-`d` share at least one point (touching counts).
fn segments_touch(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let d1 = cross(c, d, a).signum();
    let d2 = cross(c, d, b).signum();
    let d3 = cross(a, b, c).signum();
    let d4 = cross(a, b, d).signum();
    if d1 * d2 < 0 && d3 * d4 < 0 {
        return true;
    }
    (d1 == 0 && on_segment(a, c, d)) || (d2 == 0 && on_segment(b, c, d)) || (d3 == 0 && on_segment(c, a, b)) || (d4 == 0 && on_segment(d, a, b))
}

/// Segments cross at a single point inside both (endpoints and touching do not count).
pub fn segments_cross(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let d1 = cross(c, d, a).signum();
    let d2 = cross(c, d, b).signum();
    let d3 = cross(a, b, c).signum();
    let d4 = cross(a, b, d).signum();
    d1 * d2 < 0 && d3 * d4 < 0
}

/// Two neighbouring edges that lie on one line and point back along each other.
fn folds_back(prev: Pt, corner: Pt, next: Pt) -> bool {
    let (ux, uy) = (v(prev[0]) - v(corner[0]), v(prev[1]) - v(corner[1]));
    let (wx, wy) = (v(next[0]) - v(corner[0]), v(next[1]) - v(corner[1]));
    ux * wy - uy * wx == 0 && ux * wx + uy * wy < 0
}

fn self_intersects(poly: &[Pt]) -> bool {
    let n = poly.len();
    for i in 0..n {
        for j in i + 1..n {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            let (c, d) = (poly[j], poly[(j + 1) % n]);
            if j == i + 1 {
                // Edges i and i+1 share the corner b.
                if folds_back(a, b, d) {
                    return true;
                }
            } else if i == 0 && j == n - 1 {
                // Edges n-1 and 0 share the corner a.
                if folds_back(c, a, b) {
                    return true;
                }
            } else if segments_touch(a, b, c, d) {
                return true;
            }
        }
    }
    false
}

/// Ray casting. Points exactly on an edge may fall either way.
fn point_in_polygon(p: Pt, poly: &[Pt]) -> bool {
    let mut inside = false;
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (v(a[1]) > v(p[1])) != (v(b[1]) > v(p[1])) {
            // Is p left of the edge at height p.y? Multiplied out to stay in integers.
            let dy = v(b[1]) - v(a[1]);
            let lhs = (v(p[0]) - v(a[0])) * dy;
            let rhs = (v(p[1]) - v(a[1])) * (v(b[0]) - v(a[0]));
            if (dy > 0 && lhs < rhs) || (dy < 0 && lhs > rhs) {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// Corner radius limited so the arcs fit the sides (never negative).
fn clamp_radius(w: Nm, h: Nm, r: Nm) -> i128 {
    let hi = (v(w).min(v(h)) / 2).max(0);
    v(r).clamp(0, hi)
}

fn rounded_rect_contains(w: Nm, h: Nm, r: Nm, p: Pt) -> bool {
    let (x, y) = (v(p[0]), v(p[1]));
    let (wv, hv) = (v(w), v(h));
    let r = clamp_radius(w, h, r);
    if x < 0 || y < 0 || x > wv || y > hv {
        return false;
    }
    // Only points in a corner square can be cut off by its arc.
    let left = x < r;
    let right = x > wv - r;
    let top = y < r;
    let bottom = y > hv - r;
    if !(left || right) || !(top || bottom) {
        return true;
    }
    let cx = if left { r } else { wv - r };
    let cy = if top { r } else { hv - r };
    let (dx, dy) = (x - cx, y - cy);
    dx * dx + dy * dy <= r * r
}

/// Rounded rectangle as a polygon, clockwise in y-down screen terms, starting at the top-left arc.
fn rounded_rect_polygon(w: Nm, h: Nm, corner: Nm) -> Vec<Pt> {
    let (wf, hf) = (w.0 as f64, h.0 as f64);
    let r = clamp_radius(w, h, corner) as f64;
    if r <= 0.0 {
        return vec![[Nm(0), Nm(0)], [w, Nm(0)], [w, h], [Nm(0), h]];
    }
    // (centre x, centre y, first angle in degrees); each arc sweeps 90 degrees.
    let arcs = [(r, r, 180.0), (wf - r, r, 270.0), (wf - r, hf - r, 0.0), (r, hf - r, 90.0)];
    let mut out: Vec<Pt> = Vec::with_capacity(4 * (CORNER_SEGMENTS + 1));
    for (cx, cy, start) in arcs {
        for k in 0..=CORNER_SEGMENTS {
            let a = (start + 90.0 * k as f64 / CORNER_SEGMENTS as f64).to_radians();
            let x = (cx + r * a.cos()).round() as i64;
            let y = (cy + r * a.sin()).round() as i64;
            out.push([Nm(x), Nm(y)]);
        }
    }
    clean(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Pcb;

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn rounded(w: f64, h: f64, r: f64) -> Pcb {
        Pcb {
            board_w: Nm::from_mm(w),
            board_h: Nm::from_mm(h),
            corner: Nm::from_mm(r),
            ..Pcb::default()
        }
    }

    /// An L: a 10 x 10 mm board with the top-right 6 x 6 mm corner cut away.
    fn l_shape() -> Vec<Pt> {
        vec![mm(0.0, 0.0), mm(10.0, 0.0), mm(10.0, 4.0), mm(4.0, 4.0), mm(4.0, 10.0), mm(0.0, 10.0)]
    }

    #[test]
    fn rounded_corner_cuts_off_the_corner_square() {
        let pcb = rounded(10.0, 10.0, 3.0);
        // Inside the rectangle, but outside the 3 mm radius of the top-left corner.
        assert!(!pcb.board_contains(mm(0.5, 0.5)));
        // Inside the arc.
        assert!(pcb.board_contains(mm(3.0, 3.0)));
        // Middle of each side is on the board.
        assert!(pcb.board_contains(mm(0.0, 5.0)));
        assert!(pcb.board_contains(mm(5.0, 0.0)));
        // Outside the rectangle.
        assert!(!pcb.board_contains(mm(-0.1, 5.0)));
        assert!(!pcb.board_contains(mm(10.1, 5.0)));
    }

    #[test]
    fn square_corners_are_a_plain_rectangle() {
        let pcb = rounded(10.0, 10.0, 0.0);
        assert!(pcb.board_contains(mm(0.2, 0.2)));
        assert_eq!(pcb.board_polygon().len(), 4);
    }

    #[test]
    fn rounded_polygon_has_arcs_and_stays_inside_the_rectangle() {
        let pcb = rounded(10.0, 10.0, 3.0);
        let poly = pcb.board_polygon();
        assert_eq!(poly.len(), 4 * (CORNER_SEGMENTS + 1));
        for q in &poly {
            assert!(q[0] >= Nm::ZERO && q[0] <= Nm::from_mm(10.0));
            assert!(q[1] >= Nm::ZERO && q[1] <= Nm::from_mm(10.0));
        }
        assert!(point_in_polygon(mm(5.0, 5.0), &poly));
        assert!(!point_in_polygon(mm(0.5, 0.5), &poly));
    }

    #[test]
    fn concave_polygon_contains_the_arm_but_not_the_notch() {
        let mut pcb = Pcb::default();
        pcb.set_outline(l_shape()).unwrap();
        assert!(pcb.board_contains(mm(2.0, 2.0)));
        assert!(pcb.board_contains(mm(7.0, 2.0)));
        assert!(pcb.board_contains(mm(2.0, 7.0)));
        assert!(!pcb.board_contains(mm(7.0, 7.0)));
        assert!(!pcb.board_contains(mm(11.0, 2.0)));
    }

    #[test]
    fn set_outline_updates_the_extent() {
        let mut pcb = Pcb::default();
        pcb.set_outline(l_shape()).unwrap();
        assert_eq!(pcb.board_w, Nm::from_mm(10.0));
        assert_eq!(pcb.board_h, Nm::from_mm(10.0));
        assert_eq!(pcb.board_size(), (Nm::from_mm(10.0), Nm::from_mm(10.0)));
    }

    #[test]
    fn bounds_size_and_far_corner_of_an_outline_away_from_the_origin() {
        let mut pcb = Pcb::default();
        pcb.set_outline(vec![mm(10.0, 20.0), mm(70.0, 20.0), mm(70.0, 60.0), mm(10.0, 60.0)]).unwrap();
        assert_eq!(pcb.board_bounds(), Some((mm(10.0, 20.0), mm(70.0, 60.0))));
        assert_eq!(pcb.board_size(), (Nm::from_mm(60.0), Nm::from_mm(40.0)));
        assert_eq!(pcb.board_max(), (Nm::from_mm(70.0), Nm::from_mm(60.0)));
        assert_eq!(pcb.flip_axis(), Nm::from_mm(80.0));
        // The rectangle starts at the origin: size and far corner are the same.
        let rect = rounded(80.0, 64.0, 3.0);
        assert_eq!(rect.board_bounds(), Some((mm(0.0, 0.0), mm(80.0, 64.0))));
        assert_eq!(rect.board_size(), rect.board_max());
        assert_eq!(rect.flip_axis(), rect.board_w);
    }

    #[test]
    fn set_outline_refuses_fewer_than_three_points() {
        let mut pcb = Pcb::default();
        assert!(pcb.set_outline(vec![mm(0.0, 0.0), mm(5.0, 0.0)]).is_err());
        // Repeated corners do not count.
        assert!(pcb.set_outline(vec![mm(0.0, 0.0), mm(0.0, 0.0), mm(5.0, 0.0), mm(0.0, 0.0)]).is_err());
        assert!(pcb.outline.is_none());
    }

    #[test]
    fn set_outline_refuses_negative_points_and_changes_nothing() {
        let mut pcb = Pcb::default();
        let (w, h) = (pcb.board_w, pcb.board_h);
        let err = pcb.set_outline(vec![mm(0.0, 0.0), mm(5.0, 0.0), mm(5.0, -1.0)]).unwrap_err();
        assert!(err.contains("negative"));
        assert!(pcb.outline.is_none());
        assert_eq!((pcb.board_w, pcb.board_h), (w, h));
    }

    #[test]
    fn set_outline_refuses_a_self_intersecting_bow_tie() {
        let mut pcb = Pcb::default();
        // Unequal lobes, so the net area is not zero and the crossing check is what refuses it.
        let bow = vec![mm(0.0, 0.0), mm(10.0, 10.0), mm(10.0, 0.0), mm(0.0, 5.0)];
        assert!(pcb.set_outline(bow).unwrap_err().contains("crosses"));
        assert!(pcb.outline.is_none());
    }

    #[test]
    fn set_outline_refuses_a_fold_back_and_zero_area() {
        let mut pcb = Pcb::default();
        // The last edge doubles back over the first one.
        let fold = vec![mm(0.0, 0.0), mm(10.0, 0.0), mm(5.0, 0.0)];
        assert!(pcb.set_outline(fold).is_err());
        let flat = vec![mm(0.0, 0.0), mm(5.0, 0.0), mm(10.0, 0.0), mm(10.0, 0.0)];
        assert!(pcb.set_outline(flat).is_err());
        assert!(pcb.outline.is_none());
    }

    #[test]
    fn polygon_area_of_the_l_shape() {
        let mut pcb = Pcb::default();
        pcb.set_outline(l_shape()).unwrap();
        // 10 x 4 bottom strip plus 4 x 6 upright arm.
        assert!((pcb.board_area() - 64.0).abs() < 1e-4);
    }

    #[test]
    fn rectangle_area_is_width_times_height() {
        let pcb = rounded(80.0, 64.0, 3.0);
        assert_eq!(pcb.board_area(), 80.0 * 64.0);
    }

    #[test]
    fn reset_returns_to_the_rectangle_of_the_same_extent() {
        let mut pcb = Pcb::default();
        pcb.set_outline(l_shape()).unwrap();
        pcb.reset_outline_rect();
        assert!(pcb.outline.is_none());
        assert_eq!((pcb.board_w, pcb.board_h), (Nm::from_mm(10.0), Nm::from_mm(10.0)));
    }

    #[test]
    fn outline_survives_a_serde_round_trip() {
        let mut pcb = Pcb::default();
        pcb.set_outline(l_shape()).unwrap();
        let json = serde_json::to_string(&pcb).unwrap();
        let back: Pcb = serde_json::from_str(&json).unwrap();
        assert_eq!(back.outline, pcb.outline);
        assert_eq!((back.board_w, back.board_h), (pcb.board_w, pcb.board_h));
    }

    fn pt(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    #[test]
    fn a_board_with_no_shape_is_no_board() {
        let p = Pcb {
            no_board: true,
            outline: None,
            ..Pcb::default()
        };
        assert!(!p.has_board());
        assert!(p.board_polygon().is_empty());
        assert!(!p.board_contains(pt(1.0, 1.0)));
        assert_eq!(p.board_size(), (Nm::ZERO, Nm::ZERO));
        assert_eq!(p.board_bounds(), None);
        assert_eq!(p.board_area(), 0.0);
    }

    #[test]
    fn four_lines_make_a_rectangle_shape() {
        let parts = vec![
            vec![pt(0.0, 0.0), pt(10.0, 0.0)],
            vec![pt(10.0, 0.0), pt(10.0, 5.0)],
            vec![pt(10.0, 5.0), pt(0.0, 5.0)],
            vec![pt(0.0, 5.0), pt(0.0, 0.0)],
        ];
        let poly = closed_loop_from_pieces(parts).unwrap();
        assert_eq!(poly.len(), 4);
        let mut p = Pcb {
            no_board: true,
            ..Pcb::default()
        };
        p.set_outline(poly).unwrap();
        assert!(p.has_board());
        assert_eq!(p.board_size(), (Nm::from_mm(10.0), Nm::from_mm(5.0)));
        assert!((p.board_area() - 50.0).abs() < 1e-3);
    }

    #[test]
    fn pieces_given_in_any_order_and_direction_still_close() {
        let parts = vec![
            vec![pt(10.0, 5.0), pt(0.0, 5.0)],
            vec![pt(0.0, 0.0), pt(10.0, 0.0)],
            vec![pt(10.0, 0.0), pt(10.0, 5.0)],
            vec![pt(0.0, 0.0), pt(0.0, 5.0)],
        ];
        assert_eq!(closed_loop_from_pieces(parts).unwrap().len(), 4);
    }

    #[test]
    fn an_open_chain_is_refused() {
        let parts = vec![
            vec![pt(0.0, 0.0), pt(10.0, 0.0)],
            vec![pt(10.0, 0.0), pt(10.0, 5.0)],
            vec![pt(10.0, 5.0), pt(0.0, 5.0)],
        ];
        let err = closed_loop_from_pieces(parts).unwrap_err();
        assert!(err.contains("open gap"), "{err}");
    }

    #[test]
    fn a_piece_that_does_not_join_is_refused() {
        let parts = vec![
            vec![pt(0.0, 0.0), pt(10.0, 0.0), pt(10.0, 5.0), pt(0.0, 0.0)],
            vec![pt(50.0, 50.0), pt(60.0, 50.0)],
        ];
        let err = closed_loop_from_pieces(parts).unwrap_err();
        assert!(err.contains("1 piece"), "{err}");
        assert!(closed_loop_from_pieces(vec![]).is_err());
    }

    #[test]
    fn a_circle_arc_closes_with_a_line_chord() {
        // Half a circle of radius 5 around (5, 0) and the diameter back: a closed D shape.
        let mut parts = vec![arc_points([Nm::from_mm(5.0), Nm::ZERO], Nm::from_mm(5.0), 0.0, 180.0)];
        parts.push(vec![pt(0.0, 0.0), pt(10.0, 0.0)]);
        let poly = closed_loop_from_pieces(parts).unwrap();
        assert!(poly.len() > 10, "the arc is sampled: {}", poly.len());
        let mut p = Pcb {
            no_board: true,
            ..Pcb::default()
        };
        p.set_outline(poly).unwrap();
        assert!((p.board_area() - 39.27).abs() < 0.2, "half disc area {}", p.board_area());
    }

    #[test]
    fn the_tolerance_is_one_micrometre() {
        let near = Pt::from([Nm::from_mm(10.0) + Nm(900), Nm::ZERO]);
        let parts = vec![
            vec![pt(0.0, 0.0), pt(10.0, 0.0)],
            vec![near, pt(10.0, 5.0)],
            vec![pt(10.0, 5.0), pt(0.0, 5.0)],
            vec![pt(0.0, 5.0), pt(0.0, 0.0)],
        ];
        assert!(closed_loop_from_pieces(parts).is_ok(), "0.9 um apart joins");
        let far = Pt::from([Nm::from_mm(10.0) + Nm(5_000), Nm::ZERO]);
        let parts = vec![
            vec![pt(0.0, 0.0), pt(10.0, 0.0)],
            vec![far, pt(10.0, 5.0)],
            vec![pt(10.0, 5.0), pt(0.0, 5.0)],
            vec![pt(0.0, 5.0), pt(0.0, 0.0)],
        ];
        assert!(closed_loop_from_pieces(parts).is_err(), "5 um apart does not");
    }
}
