//! Buses and bus entries: the thick polyline that carries several nets, and the short 45 degree
//! segments that join single wires to it.

use super::draw::{on_screen, pts_seen, SchColors};
use super::geom::{p2, seg_dist};
use super::View;
use crate::model::*;
use eframe::egui::{Painter, Pos2, Rect, Shape, Stroke};

pub fn bus_bbox(b: &Bus) -> Rect {
    Rect::from_points(&b.points.iter().map(|q| p2(*q)).collect::<Vec<_>>())
}

pub fn entry_bbox(e: &BusEntry) -> Rect {
    Rect::from_points(&[p2(e.a), p2(e.b)])
}

pub fn bus_hit(b: &Bus, w: Pos2, tol: f32) -> bool {
    b.points.windows(2).any(|s| seg_dist(w, p2(s[0]), p2(s[1])) <= tol)
}

pub fn entry_hit(e: &BusEntry, w: Pos2, tol: f32) -> bool {
    seg_dist(w, p2(e.a), p2(e.b)) <= tol
}

/// The point of the nearest bus segment to `p`, when that segment is within `reach` (used to start
/// a bus entry exactly on the bus).
pub fn nearest_on_bus(sheet: &Sheet, p: Pos2, reach: f32) -> Option<Pos2> {
    let mut best: Option<(f32, Pos2)> = None;
    for b in &sheet.buses {
        for s in b.points.windows(2) {
            let (a, c) = (p2(s[0]), p2(s[1]));
            let ab = c - a;
            let t = if ab.length_sq() > 0.0 {
                ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let q = a + ab * t;
            let d = q.distance(p);
            if d <= reach && best.is_none_or(|x| d < x.0) {
                best = Some((d, q));
            }
        }
    }
    best.map(|x| x.1)
}

/// Screen width of a bus: clearly thicker than a wire.
pub fn bus_width(zoom: f32) -> f32 {
    (2.5 * zoom).clamp(2.0, 6.0)
}

pub fn draw_bus(pt: &Painter, v: &View, b: &Bus, c: &SchColors) {
    let pts: Vec<Pos2> = b.points.iter().map(|q| v.to_screen(p2(*q))).collect();
    if !pts_seen(pt, &pts) {
        return;
    }
    pt.add(Shape::line(pts, Stroke::new(bus_width(v.zoom), c.bus)));
}

pub fn draw_entry(pt: &Painter, v: &View, e: &BusEntry, c: &SchColors) {
    if !on_screen(pt, v, entry_bbox(e)) {
        return;
    }
    pt.line_segment([v.to_screen(p2(e.a)), v.to_screen(p2(e.b))], Stroke::new(v.zoom.clamp(1.0, 4.0), c.wire));
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn bus_hit_is_on_its_segments() {
        let b = Bus {
            color: None,
            locked: false,
            width: Default::default(),
            points: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 50.0]],
        };
        assert!(bus_hit(&b, pos2(50.0, 2.0), 3.0));
        assert!(bus_hit(&b, pos2(101.0, 30.0), 3.0));
        assert!(!bus_hit(&b, pos2(50.0, 20.0), 3.0));
    }

    #[test]
    fn bus_entry_hit_and_on_bus() {
        let s = Sheet {
            buses: vec![Bus {
                color: None,
                locked: false,
                width: Default::default(),
                points: vec![[0.0, 0.0], [100.0, 0.0]],
            }],
            bus_entries: vec![BusEntry {
                locked: false,
                a: [40.0, 0.0],
                b: [50.0, 10.0],
            }],
            ..Sheet::default()
        };
        assert!(entry_hit(&s.bus_entries[0], pos2(45.0, 5.0), 1.0));
        assert!(!entry_hit(&s.bus_entries[0], pos2(70.0, 5.0), 1.0));
        assert_eq!(nearest_on_bus(&s, pos2(41.0, 2.0), 3.0), Some(pos2(41.0, 0.0)));
        assert_eq!(nearest_on_bus(&s, pos2(40.0, 10.0), 0.5), None);
    }
}
