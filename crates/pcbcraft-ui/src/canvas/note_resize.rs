//! Resizing a note's box by its eight handles (corners and edge midpoints), in the schematic and on the board.
//! Pure geometry in the editor's own units: the editor snaps the pointer, asks `resize` for the new box and draws
//! the handles with `paint`.

use eframe::egui::{pos2, vec2, Color32, CursorIcon, Painter, Pos2, Rect, Stroke};

/// Side of a handle square on screen, in points.
pub const HANDLE_PX: f32 = 6.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handle {
    NW,
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
}

/// The eight handles, corners first.
pub const HANDLES: [Handle; 8] = [Handle::NW, Handle::N, Handle::NE, Handle::E, Handle::SE, Handle::S, Handle::SW, Handle::W];

impl Handle {
    /// Whether dragging the handle moves the box's left edge, right edge, top edge or bottom edge.
    fn moves_left(self) -> bool {
        matches!(self, Handle::NW | Handle::W | Handle::SW)
    }
    fn moves_right(self) -> bool {
        matches!(self, Handle::NE | Handle::E | Handle::SE)
    }
    fn moves_top(self) -> bool {
        matches!(self, Handle::NW | Handle::N | Handle::NE)
    }
    fn moves_bottom(self) -> bool {
        matches!(self, Handle::SW | Handle::S | Handle::SE)
    }

    /// Where the handle sits on the box `r`.
    pub fn point(self, r: Rect) -> Pos2 {
        let x = if self.moves_left() {
            r.min.x
        } else if self.moves_right() {
            r.max.x
        } else {
            r.center().x
        };
        let y = if self.moves_top() {
            r.min.y
        } else if self.moves_bottom() {
            r.max.y
        } else {
            r.center().y
        };
        pos2(x, y)
    }

    /// The resize cursor shown over the handle.
    pub fn cursor(self) -> CursorIcon {
        match self {
            Handle::NW | Handle::SE => CursorIcon::ResizeNwSe,
            Handle::NE | Handle::SW => CursorIcon::ResizeNeSw,
            Handle::N | Handle::S => CursorIcon::ResizeVertical,
            Handle::E | Handle::W => CursorIcon::ResizeHorizontal,
        }
    }
}

/// The handles of the box `r` with their points (same units as `r`).
pub fn handles(r: Rect) -> [(Handle, Pos2); 8] {
    HANDLES.map(|h| (h, h.point(r)))
}

/// The handle under the point `p` within `tol` (same units as `r`), the nearest one when several are.
pub fn handle_at(r: Rect, p: Pos2, tol: f32) -> Option<Handle> {
    handles(r)
        .into_iter()
        .map(|(h, q)| (h, q.distance(p)))
        .filter(|(_, d)| *d <= tol)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(h, _)| h)
}

/// The box after dragging `h` of the box `r` to `to` (the pointer, already snapped by the editor). The edges the
/// handle moves follow `to`; the opposite edges stay where they are. No side gets shorter than `min`, so a box never
/// turns inside out.
pub fn resize(r: Rect, h: Handle, to: Pos2, min: f32) -> Rect {
    resize_min(r, h, to, min, min)
}

/// `resize` with a minimum width and height of their own (a box whose two sides have different limits, such as a
/// sheet symbol that must hold its entries along each edge).
pub fn resize_min(r: Rect, h: Handle, to: Pos2, min_w: f32, min_h: f32) -> Rect {
    let (mut left, mut right, mut top, mut bottom) = (r.min.x, r.max.x, r.min.y, r.max.y);
    if h.moves_left() {
        left = to.x.min(right - min_w);
    }
    if h.moves_right() {
        right = to.x.max(left + min_w);
    }
    if h.moves_top() {
        top = to.y.min(bottom - min_h);
    }
    if h.moves_bottom() {
        bottom = to.y.max(top + min_h);
    }
    Rect::from_min_max(pos2(left, top), pos2(right, bottom))
}

/// The height per unit of width of a picture of `px` pixels turned `rot` quarter turns.
pub fn picture_ratio(px: [u32; 2], rot: u8) -> Option<f32> {
    if px[0] == 0 || px[1] == 0 {
        return None;
    }
    let r = px[1] as f32 / px[0] as f32;
    Some(if rot % 2 == 1 { 1.0 / r } else { r })
}

/// `resize_min` for a picture: with `ratio` (height per unit of width) the box keeps its shape. A corner keeps the
/// opposite corner and takes the larger of the two sizes the pointer gives; an edge keeps its opposite edge and
/// the box stays centred on the other axis. Without a ratio this is `resize_min`.
pub fn resize_ratio(r: Rect, h: Handle, to: Pos2, min: f32, ratio: Option<f32>) -> Rect {
    let Some(ratio) = ratio.filter(|k| *k > 0.0) else {
        return resize_min(r, h, to, min, min);
    };
    let corner = (h.moves_left() || h.moves_right()) && (h.moves_top() || h.moves_bottom());
    if corner {
        // The corner opposite the handle stays put.
        let anchor = pos2(if h.moves_left() { r.max.x } else { r.min.x }, if h.moves_top() { r.max.y } else { r.min.y });
        let (dx, dy) = (to.x - anchor.x, to.y - anchor.y);
        let w = dx.abs().max(dy.abs() / ratio).max(min);
        let hh = w * ratio;
        let sx = if dx < 0.0 { -1.0 } else { 1.0 };
        let sy = if dy < 0.0 { -1.0 } else { 1.0 };
        let far = pos2(anchor.x + sx * w, anchor.y + sy * hh);
        return Rect::from_two_pos(anchor, far);
    }
    if h.moves_left() || h.moves_right() {
        // A side edge: the width follows the pointer, the height follows the width about the centre line.
        let base = resize_min(r, h, to, min, min);
        let w = base.width();
        let hh = w * ratio;
        let cy = r.center().y;
        Rect::from_min_max(pos2(base.min.x, cy - hh / 2.0), pos2(base.max.x, cy + hh / 2.0))
    } else {
        // A top or bottom edge: the height follows the pointer, the width follows the height about the centre.
        let base = resize_min(r, h, to, min, min);
        let hh = base.height();
        let w = hh / ratio;
        let cx = r.center().x;
        Rect::from_min_max(pos2(cx - w / 2.0, base.min.y), pos2(cx + w / 2.0, base.max.y))
    }
}

/// Paints the handles of a box whose handle points are `pts` (screen points, from `handles`): a filled square of
/// `HANDLE_PX` in `colour`, with a thin light edge so it reads on the paper and on the objects.
pub fn paint(p: &Painter, pts: &[(Handle, Pos2)], colour: Color32) {
    let edge = Stroke::new(1.0_f32, Color32::WHITE);
    for (_, q) in pts {
        let r = Rect::from_center_size(*q, vec2(HANDLE_PX, HANDLE_PX));
        p.rect(r, 0.0, colour, edge, eframe::egui::StrokeKind::Outside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::snap_to;

    fn r() -> Rect {
        Rect::from_min_max(pos2(10.0, 20.0), pos2(50.0, 60.0))
    }

    #[test]
    fn eight_handles_on_corners_and_midpoints() {
        let hs = handles(r());
        let at = |h: Handle| hs.iter().find(|(k, _)| *k == h).unwrap().1;
        assert_eq!(at(Handle::NW), pos2(10.0, 20.0));
        assert_eq!(at(Handle::N), pos2(30.0, 20.0));
        assert_eq!(at(Handle::NE), pos2(50.0, 20.0));
        assert_eq!(at(Handle::E), pos2(50.0, 40.0));
        assert_eq!(at(Handle::SE), pos2(50.0, 60.0));
        assert_eq!(at(Handle::S), pos2(30.0, 60.0));
        assert_eq!(at(Handle::SW), pos2(10.0, 60.0));
        assert_eq!(at(Handle::W), pos2(10.0, 40.0));
    }

    #[test]
    fn each_handle_is_hit_at_its_point_and_not_inside() {
        for (h, q) in handles(r()) {
            assert_eq!(handle_at(r(), q, 2.0), Some(h), "{h:?}");
        }
        assert_eq!(handle_at(r(), pos2(30.0, 40.0), 2.0), None, "the middle of the box is not a handle");
    }

    #[test]
    fn se_handle_moves_the_right_and_bottom_edges_only() {
        let out = resize(r(), Handle::SE, pos2(80.0, 90.0), 4.0);
        assert_eq!(out, Rect::from_min_max(pos2(10.0, 20.0), pos2(80.0, 90.0)));
    }

    #[test]
    fn nw_handle_moves_the_left_and_top_edges_only() {
        let out = resize(r(), Handle::NW, pos2(0.0, 5.0), 4.0);
        assert_eq!(out, Rect::from_min_max(pos2(0.0, 5.0), pos2(50.0, 60.0)));
    }

    #[test]
    fn edge_handles_move_one_side() {
        assert_eq!(
            resize(r(), Handle::E, pos2(70.0, 999.0), 4.0),
            Rect::from_min_max(pos2(10.0, 20.0), pos2(70.0, 60.0))
        );
        assert_eq!(
            resize(r(), Handle::N, pos2(-5.0, 30.0), 4.0),
            Rect::from_min_max(pos2(10.0, 30.0), pos2(50.0, 60.0))
        );
        assert_eq!(
            resize(r(), Handle::W, pos2(0.0, -9.0), 4.0),
            Rect::from_min_max(pos2(0.0, 20.0), pos2(50.0, 60.0))
        );
        assert_eq!(
            resize(r(), Handle::S, pos2(-9.0, 75.0), 4.0),
            Rect::from_min_max(pos2(10.0, 20.0), pos2(50.0, 75.0))
        );
    }

    #[test]
    fn the_box_keeps_the_minimum_size_and_the_opposite_side_stays() {
        // Dragging the east edge past the west one stops at the minimum width.
        let out = resize(r(), Handle::E, pos2(2.0, 40.0), 8.0);
        assert_eq!(out.min.x, 10.0);
        assert_eq!(out.max.x, 18.0);
        // Dragging the north-west corner past the south-east one stops at the minimum on both axes.
        let out = resize(r(), Handle::NW, pos2(99.0, 99.0), 8.0);
        assert_eq!(out.min, pos2(42.0, 52.0));
        assert_eq!(out.max, pos2(50.0, 60.0));
        assert!(out.width() >= 8.0 && out.height() >= 8.0);
    }

    #[test]
    fn snapped_handles_land_on_the_grid_with_two_steps_minimum() {
        let g = 10.0;
        let origin = pos2(0.0, 0.0);
        // The pointer at (63, 58) snaps to (60, 60) before the resize.
        let to = snap_to(pos2(63.0, 58.0), g, origin);
        assert_eq!(to, pos2(60.0, 60.0));
        assert_eq!(resize(r(), Handle::SE, to, 2.0 * g), Rect::from_min_max(pos2(10.0, 20.0), pos2(60.0, 60.0)));
        // Closer than two steps to the opposite corner: the box stops at two steps.
        let to = snap_to(pos2(12.0, 22.0), g, origin);
        let out = resize(r(), Handle::NW, to, 2.0 * g);
        assert_eq!(out.min, pos2(10.0, 20.0));
        assert_eq!(out.max, pos2(50.0, 60.0));
        let out = resize(Rect::from_min_max(pos2(0.0, 0.0), pos2(40.0, 40.0)), Handle::SE, pos2(12.0, 14.0), 20.0);
        assert_eq!(out.max, pos2(20.0, 20.0));
    }

    #[test]
    fn a_corner_keeps_the_ratio_and_the_opposite_corner() {
        // 2:1 box; dragging the south-east corner to (80, 60) keeps the north-west corner and takes the larger size.
        let out = resize_ratio(r(), Handle::SE, pos2(80.0, 60.0), 1.0, Some(0.5));
        assert_eq!(out.min, pos2(10.0, 20.0));
        assert!((out.height() - out.width() * 0.5).abs() < 1e-3, "{out:?}");
        assert!(out.width() >= 70.0 - 1e-3, "the wider pointer offset wins");
        // Dragging the north-west corner past the south-east one keeps the ratio the other way round.
        let out = resize_ratio(r(), Handle::NW, pos2(0.0, 0.0), 1.0, Some(0.5));
        assert_eq!(out.max, pos2(50.0, 60.0));
        assert!((out.height() - out.width() * 0.5).abs() < 1e-3);
        // Free (no ratio) is the plain resize.
        assert_eq!(
            resize_ratio(r(), Handle::SE, pos2(80.0, 90.0), 1.0, None),
            resize_min(r(), Handle::SE, pos2(80.0, 90.0), 1.0, 1.0)
        );
    }

    #[test]
    fn an_edge_keeps_the_ratio_about_the_centre() {
        let out = resize_ratio(r(), Handle::E, pos2(90.0, 999.0), 1.0, Some(1.0));
        assert_eq!(out.min.x, 10.0);
        assert_eq!(out.width(), 80.0);
        assert!((out.height() - 80.0).abs() < 1e-3);
        assert!((out.center().y - 40.0).abs() < 1e-3, "centred on the old middle");
    }

    #[test]
    fn picture_ratio_turns_with_the_picture() {
        assert_eq!(picture_ratio([48, 24], 0), Some(0.5));
        assert_eq!(picture_ratio([48, 24], 1), Some(2.0));
        assert_eq!(picture_ratio([0, 24], 0), None);
    }

    #[test]
    fn cursors_follow_the_handle_direction() {
        assert_eq!(Handle::NW.cursor(), CursorIcon::ResizeNwSe);
        assert_eq!(Handle::NE.cursor(), CursorIcon::ResizeNeSw);
        assert_eq!(Handle::N.cursor(), CursorIcon::ResizeVertical);
        assert_eq!(Handle::W.cursor(), CursorIcon::ResizeHorizontal);
    }
}
