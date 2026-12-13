//! Grid zones (Grid Manager): which zone's grid applies at a point, how a point snaps to it, and how the
//! zones are drawn. A zone is drawn only inside its area. Priority is the list order (`Pcb::grid_zones`):
//! the first enabled zone whose area holds the point is the grid in use; outside every area the board's
//! global grid (`Pcb::grid`, drawn by `guides::draw_grid`) applies.

use super::guides::{dot_stride, grid_origin};
use super::poly::point_in_polygon;
use super::{PView, PcbState};
use crate::model::{GridArea, GridKind, GridZone, Pcb};
use crate::units::pt_from_mm_f32;
use eframe::egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Response, Stroke, StrokeKind};

/// Most circles and rays drawn for one polar zone.
const POLAR_MAX_CIRCLES: usize = 400;
const POLAR_MAX_RAYS: usize = 720;
/// Most dots drawn for one Cartesian zone.
const ZONE_DOT_MAX: f64 = 60_000.0;

/// Index of the enabled zone in use at `w` (board mm): the first one in priority order whose area holds `w`.
pub fn zone_at(pcb: &Pcb, w: Pos2) -> Option<usize> {
    pcb.grid_zones.iter().position(|z| z.on && area_contains(pcb, &z.area, w))
}

/// Whether `w` is inside `area` (board mm).
pub fn area_contains(pcb: &Pcb, area: &GridArea, w: Pos2) -> bool {
    match area {
        GridArea::Board => !pcb.has_board() || pcb.board_contains(pt_from_mm_f32([w.x, w.y])),
        GridArea::Rect { a, b } => area_rect(a, b).contains(w),
        GridArea::Room(name) => room_outline(pcb, name).is_some_and(|poly| point_in_polygon(&poly, w)),
    }
}

fn area_rect(a: &[crate::units::Nm; 2], b: &[crate::units::Nm; 2]) -> Rect {
    Rect::from_two_pos(pos2(a[0].mm(), a[1].mm()), pos2(b[0].mm(), b[1].mm()))
}

fn room_outline(pcb: &Pcb, name: &str) -> Option<Vec<Pos2>> {
    let room = pcb.rooms.iter().find(|r| r.name == name)?;
    Some(room.outline.iter().map(|p| pos2(p[0].mm(), p[1].mm())).collect())
}

/// Bounding box of an area in board mm, for drawing and for the board-wide areas (None = the whole board).
fn area_bounds(pcb: &Pcb, area: &GridArea) -> Option<Rect> {
    match area {
        GridArea::Board => None,
        GridArea::Rect { a, b } => Some(area_rect(a, b)),
        GridArea::Room(_) => {
            let poly = match area {
                GridArea::Room(n) => room_outline(pcb, n),
                _ => None,
            }?;
            let mut r = Rect::NOTHING;
            for p in poly {
                r.extend_with(p);
            }
            Some(r)
        }
    }
}

/// The origin a zone counts its grid from (board mm): its own, else the board's grid origin.
pub fn zone_origin(pcb: &Pcb, z: &GridZone) -> Pos2 {
    match z.origin {
        Some(o) => pos2(o[0].mm(), o[1].mm()),
        None => grid_origin(pcb),
    }
}

/// Snaps `w` to the grid of zone `z` counted from `origin` (board mm). Cartesian: each axis to its step.
/// Polar: the radius to the radial step and the angle (counter-clockwise, y up) to the angular step.
pub fn snap_zone(z: &GridZone, origin: Pos2, w: Pos2) -> Pos2 {
    match z.kind {
        GridKind::Cartesian => {
            let (sx, sy) = (z.step.mm().max(0.01), z.step_y.mm().max(0.01));
            pos2(origin.x + ((w.x - origin.x) / sx).round() * sx, origin.y + ((w.y - origin.y) / sy).round() * sy)
        }
        GridKind::Polar => {
            let d = w - origin;
            let r = d.length();
            let rstep = z.step.mm().max(0.01);
            let rr = (r / rstep).round() * rstep;
            if rr <= 1e-6 {
                return origin;
            }
            // Angles are taken with y up (as the board shows them); the point is placed back the same way.
            let theta = (-d.y).atan2(d.x).to_degrees();
            let astep = z.angle_deg.max(0.01);
            let t = (theta / astep).round() * astep;
            let t = t.to_radians();
            pos2(origin.x + rr * t.cos(), origin.y - rr * t.sin())
        }
    }
}

/// The snapped point for the cursor `w`: the zone in use, else the global grid (`guides::global_grid_snap`).
pub fn snap_at(pcb: &Pcb, w: Pos2) -> Pos2 {
    match zone_at(pcb, w) {
        Some(i) => {
            let z = &pcb.grid_zones[i];
            snap_zone(z, zone_origin(pcb, z), w)
        }
        None => super::guides::global_grid_snap(pcb, w),
    }
}

/// The grid in use at `w` for the status bar: its name (None for the global grid) and its main step in mm.
pub fn in_use(pcb: &Pcb, w: Pos2) -> (Option<String>, f32) {
    match zone_at(pcb, w) {
        Some(i) => {
            let z = &pcb.grid_zones[i];
            (Some(z.name.clone()), z.step.mm())
        }
        None => (None, pcb.grid.mm()),
    }
}

/// Area > Pick: a drag on the board sets the rectangle of the zone being picked (`PcbState::grid_pick`). Returns
/// true when the zone changed. The press point is the pointer at the start of the drag.
pub(super) fn pick_input(pcb: &mut Pcb, st: &mut PcbState, resp: &Response, hover: Option<Pos2>) -> bool {
    let Some(zi) = st.grid_pick else { return false };
    if resp.drag_started() {
        st.grid_pick_from = hover;
    }
    if resp.drag_stopped() {
        let (from, to) = (st.grid_pick_from.take(), hover);
        st.grid_pick = None;
        if let (Some(a), Some(b), Some(z)) = (from, to, pcb.grid_zones.get_mut(zi)) {
            z.area = GridArea::Rect {
                a: pt_from_mm_f32([a.x, a.y]),
                b: pt_from_mm_f32([b.x, b.y]),
            };
            return true;
        }
    }
    false
}

/// The rectangle being dragged for Area > Pick, on screen.
pub(super) fn draw_pick(p: &Painter, pv: &PView, st: &PcbState, hover: Option<Pos2>) {
    if let (Some(_), Some(a), Some(b)) = (st.grid_pick, st.grid_pick_from, hover) {
        let r = Rect::from_two_pos(pv.s(a), pv.s(b));
        p.rect_stroke(r, 0.0, Stroke::new(1.5_f32, Color32::WHITE), StrokeKind::Inside);
    }
}

fn zone_color(z: &GridZone) -> Color32 {
    Color32::from_rgba_unmultiplied(z.color[0], z.color[1], z.color[2], z.color[3])
}

/// Draws every enabled zone's grid inside its area (2D view). Lower priorities first, so the higher ones sit on top.
pub(super) fn draw(p: &Painter, pv: &PView, pcb: &Pcb, rect: Rect) {
    let on_screen = Rect::from_two_pos(pv.w(rect.min), pv.w(rect.max));
    let board = if pcb.has_board() { Some(super::geom::pcb_bbox(pcb)) } else { None };
    for z in pcb.grid_zones.iter().rev().filter(|z| z.on) {
        // The part of the view this zone covers, in board mm.
        let mut vis = on_screen;
        if let Some(b) = area_bounds(pcb, &z.area) {
            vis = vis.intersect(b);
        }
        if let Some(b) = board {
            vis = vis.intersect(b);
        }
        if !vis.is_positive() {
            continue;
        }
        let clip = Rect::from_two_pos(pv.s(vis.min), pv.s(vis.max)).intersect(rect);
        let painter = p.with_clip_rect(clip);
        let origin = zone_origin(pcb, z);
        match z.kind {
            GridKind::Cartesian => draw_cartesian(&painter, pv, z, origin, vis),
            GridKind::Polar => draw_polar(&painter, pv, z, origin, vis),
        }
    }
}

fn draw_cartesian(p: &Painter, pv: &PView, z: &GridZone, origin: Pos2, vis: Rect) {
    let (sx, sy) = (z.step.mm().max(0.01), z.step_y.mm().max(0.01));
    // Thin the dots with the coarser of the two steps, so both axes stay crossings of the grid.
    let stride = dot_stride(sx.max(sy), pv.z(), vis.width(), vis.height());
    let (dx, dy) = (sx * stride as f32, sy * stride as f32);
    let cnt = (vis.width() as f64 / dx as f64 + 1.0) * (vis.height() as f64 / dy as f64 + 1.0);
    if cnt > ZONE_DOT_MAX {
        return;
    }
    let col = zone_color(z);
    let i0 = ((vis.min.x - origin.x) / dx).ceil() as i64;
    let i1 = ((vis.max.x - origin.x) / dx).floor() as i64;
    let j0 = ((vis.min.y - origin.y) / dy).ceil() as i64;
    let j1 = ((vis.max.y - origin.y) / dy).floor() as i64;
    for j in j0..=j1 {
        for i in i0..=i1 {
            let w = pos2(origin.x + i as f32 * dx, origin.y + j as f32 * dy);
            p.rect_filled(Rect::from_center_size(pv.s(w), vec2(1.5, 1.5)), 0.0, col);
        }
    }
}

fn draw_polar(p: &Painter, pv: &PView, z: &GridZone, origin: Pos2, vis: Rect) {
    // Thin and semi-transparent, like the global grid: the rings and rays sit behind the copper and read as background.
    let [r, g, b, a] = z.color;
    let col = Color32::from_rgba_unmultiplied(r, g, b, a / 2);
    let stroke = Stroke::new(0.5_f32, col);
    let corners = [vis.min, vis.max, pos2(vis.min.x, vis.max.y), pos2(vis.max.x, vis.min.y)];
    let reach = corners.iter().map(|c| (*c - origin).length()).fold(0.0_f32, f32::max);
    let rstep = z.step.mm().max(0.01);
    let so = pv.s(origin);
    let mut k = 1usize;
    let mut r = rstep;
    let mut count = 0;
    while r <= reach && count < POLAR_MAX_CIRCLES {
        p.circle_stroke(so, r * pv.z(), stroke);
        k += 1;
        r = rstep * k as f32;
        count += 1;
    }
    let astep = z.angle_deg.max(0.01);
    let n = ((360.0 / astep).floor() as usize).min(POLAR_MAX_RAYS);
    for j in 0..n {
        let t = (j as f32 * astep).to_radians();
        let end = pos2(origin.x + reach * t.cos(), origin.y - reach * t.sin());
        p.line_segment([so, pv.s(end)], stroke);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Pcb, Room};
    use crate::units::Nm;

    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.grid = Nm::from_mm(1.0);
        pcb
    }

    fn near(a: Pos2, b: Pos2) -> bool {
        (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3
    }

    fn rect_zone(name: &str, kind: GridKind, a: [f32; 2], b: [f32; 2]) -> GridZone {
        let mut z = GridZone::new(name, kind);
        z.area = GridArea::Rect {
            a: pt_from_mm_f32(a),
            b: pt_from_mm_f32(b),
        };
        z
    }

    #[test]
    fn priority_and_area_pick_the_snapping_grid() {
        let mut pcb = board();
        // High priority: a 0.25 mm grid in the left part; low priority: 2 mm everywhere.
        let mut fine = rect_zone("fine", GridKind::Cartesian, [0.0, 0.0], [20.0, 20.0]);
        fine.step = Nm::from_mm(0.25);
        fine.step_y = Nm::from_mm(0.25);
        let mut coarse = GridZone::new("coarse", GridKind::Cartesian);
        coarse.step = Nm::from_mm(2.0);
        coarse.step_y = Nm::from_mm(2.0);
        pcb.grid_zones = vec![fine, coarse];
        // Inside the area the first zone wins; outside it the second zone's grid applies.
        assert_eq!(zone_at(&pcb, pos2(5.0, 5.0)), Some(0));
        assert_eq!(zone_at(&pcb, pos2(30.0, 5.0)), Some(1));
        assert!(near(snap_at(&pcb, pos2(5.1, 5.1)), pos2(5.0, 5.0)), "0.25 mm grid");
        assert!(near(snap_at(&pcb, pos2(30.4, 5.1)), pos2(30.0, 6.0)), "2 mm grid");
        // A disabled zone is skipped: the next enabled one takes over.
        pcb.grid_zones[0].on = false;
        assert_eq!(zone_at(&pcb, pos2(5.0, 5.0)), Some(1));
        // Priority is the order: swapping puts the coarse zone first, and it covers the fine area too.
        pcb.grid_zones[0].on = true;
        pcb.grid_zones.swap(0, 1);
        assert_eq!(zone_at(&pcb, pos2(5.0, 5.0)), Some(0));
        assert!(near(snap_at(&pcb, pos2(5.1, 5.1)), pos2(6.0, 6.0)), "2 mm grid now first");
    }

    #[test]
    fn outside_every_area_the_global_grid_applies() {
        let mut pcb = board();
        pcb.grid_zones = vec![rect_zone("box", GridKind::Cartesian, [0.0, 0.0], [4.0, 4.0])];
        assert_eq!(zone_at(&pcb, pos2(9.0, 9.0)), None);
        // Global grid is 1 mm and counts from the board origin (no own origin set).
        assert!(near(snap_at(&pcb, pos2(9.4, 9.6)), pos2(9.0, 10.0)));
        let (name, step) = in_use(&pcb, pos2(9.0, 9.0));
        assert_eq!(name, None);
        assert!((step - 1.0).abs() < 1e-6);
    }

    #[test]
    fn room_area_uses_the_room_outline() {
        let mut pcb = board();
        pcb.rooms.push(Room {
            locked: false,
            name: "R1".into(),
            bottom: false,
            outline: vec![
                pt_from_mm_f32([0.0, 0.0]),
                pt_from_mm_f32([10.0, 0.0]),
                pt_from_mm_f32([10.0, 10.0]),
                pt_from_mm_f32([0.0, 10.0]),
            ],
            components: vec![],
            sheet: String::new(),
        });
        let mut z = GridZone::new("room", GridKind::Cartesian);
        z.area = GridArea::Room("R1".into());
        pcb.grid_zones = vec![z];
        assert_eq!(zone_at(&pcb, pos2(5.0, 5.0)), Some(0));
        assert_eq!(zone_at(&pcb, pos2(15.0, 5.0)), None);
        // A room that does not exist covers nothing.
        pcb.grid_zones[0].area = GridArea::Room("gone".into());
        assert_eq!(zone_at(&pcb, pos2(5.0, 5.0)), None);
    }

    #[test]
    fn polar_snap_rounds_radius_and_angle() {
        let mut z = GridZone::new("p", GridKind::Polar);
        z.step = Nm::from_mm(1.0);
        z.angle_deg = 15.0;
        let o = pos2(10.0, 10.0);
        // r = 3.2 mm at 40 degrees (counter-clockwise, y up) -> r 3 at 45 degrees.
        let w = o + vec2(3.2 * 40f32.to_radians().cos(), -3.2 * 40f32.to_radians().sin());
        let p = snap_zone(&z, o, w);
        let want = o + vec2(3.0 * 45f32.to_radians().cos(), -3.0 * 45f32.to_radians().sin());
        assert!(near(p, want), "{p:?} vs {want:?}");
        // Below half a radial step the point lands on the centre.
        assert!(near(snap_zone(&z, o, o + vec2(0.2, 0.1)), o));
        // A point straight up (on screen) at r = 2.4 mm: 90 degrees, r 2.
        let up = snap_zone(&z, o, o + vec2(0.0, -2.4));
        assert!(near(up, o + vec2(0.0, -2.0)), "{up:?}");
    }

    #[test]
    fn cartesian_zone_counts_from_its_own_origin() {
        let mut pcb = board();
        let mut z = GridZone::new("own", GridKind::Cartesian);
        z.step = Nm::from_mm(0.5);
        z.step_y = Nm::from_mm(0.5);
        z.origin = Some(pt_from_mm_f32([2.0, 3.0]));
        pcb.grid_zones = vec![z];
        // Crossings are at x = 2 + 0.5 k, y = 3 + 0.5 k.
        assert!(near(snap_at(&pcb, pos2(2.6, 3.1)), pos2(2.5, 3.0)));
        assert!(near(snap_at(&pcb, pos2(2.8, 3.3)), pos2(3.0, 3.5)));
        assert!(near(zone_origin(&pcb, &pcb.grid_zones[0]), pos2(2.0, 3.0)));
    }

    #[test]
    fn cartesian_zone_has_separate_x_and_y_steps() {
        let mut z = GridZone::new("xy", GridKind::Cartesian);
        z.step = Nm::from_mm(1.0);
        z.step_y = Nm::from_mm(0.5);
        let p = snap_zone(&z, pos2(0.0, 0.0), pos2(1.4, 0.6));
        assert!(near(p, pos2(1.0, 0.5)), "{p:?}");
    }
}
