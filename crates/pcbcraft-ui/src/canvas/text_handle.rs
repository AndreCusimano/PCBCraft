//! The size handle of a selected text, the same in the four editors (schematic, board, footprint editor, symbol
//! editor) and for every kind of text: a small square on the corner of the dashed selection box farthest from the
//! text's anchor. Dragging it scales the text height by how far the pointer is from the anchor, against how far the
//! handle was when the drag started; the anchor stays where it is and the height snaps to the document's step
//! (0.05 mm on boards, 1 unit on sheets). The editor keeps the drag (`TextResize`) and pushes its undo snapshot
//! (`before`) on the first change, so a drag is one undo step. Notes keep their box handles (`note_resize`).
//!
//! Pure geometry: the corners, the anchor and the pointer are given in one frame (the editor's world units, or screen
//! points for painting).

use crate::ui_kit;
use eframe::egui::{vec2, Color32, Painter, Pos2, Rect, Stroke, StrokeKind};

/// Side of the handle square on the screen, in points.
pub const HANDLE_PX: f32 = 7.0;

/// The corner of the box `corners` (in order around the box) farthest from `anchor`; of equal ones, the first
/// from the bottom-right corner (index 2) round, so a centred text gets its handle bottom right.
pub fn handle_point(corners: [Pos2; 4], anchor: Pos2) -> Pos2 {
    let mut best = corners[2];
    let mut far = best.distance(anchor);
    for k in [3, 0, 1] {
        let d = corners[k].distance(anchor);
        if d > far + 1e-4 {
            best = corners[k];
            far = d;
        }
    }
    best
}

/// Paints the handle of a selected text whose box has the screen `corners` and whose anchor is at `anchor`: on the
/// corner of the dashed selection box (`ui_kit::paint_text_selection`) farthest from the anchor.
pub fn paint(p: &Painter, corners: [Pos2; 4], anchor: Pos2, colour: Color32) {
    let outer = ui_kit::text_selection_box(corners, ui_kit::TEXT_SEL_PAD);
    let at = handle_point(outer, anchor);
    let r = Rect::from_center_size(at, vec2(HANDLE_PX, HANDLE_PX));
    p.rect_filled(r, 1.0, colour);
    p.rect_stroke(r, 1.0, Stroke::new(1.0_f32, Color32::from_black_alpha(200)), StrokeKind::Inside);
}

/// Whether `p` is on the handle of a text with `corners` and `anchor`, within `tol` (all in one frame).
pub fn hit(corners: [Pos2; 4], anchor: Pos2, p: Pos2, tol: f32) -> bool {
    handle_point(corners, anchor).distance(p) <= tol
}

/// `h` on the grid of `step` (never below one step).
pub fn snap_height(h: f32, step: f32) -> f32 {
    ((h / step).round() * step).max(step)
}

/// A drag of the size handle. `B` is the editor's undo snapshot (the document before the drag).
#[derive(Clone, Debug)]
pub struct TextResize<B> {
    /// The anchor of the text (it does not move).
    pub anchor: Pos2,
    /// Distance from the anchor to the handle at the start.
    pub d0: f32,
    /// The height at the start, in the document's unit.
    pub h0: f32,
    /// The height step (0.05 mm, 1 sheet unit).
    pub step: f32,
    /// The document before the drag: pushed on the undo stack at the first change, then None.
    pub before: Option<B>,
}

impl<B> TextResize<B> {
    /// The drag of a text with `corners`, `anchor` and height `h0`. None for a text with no size (an empty box).
    pub fn begin(corners: [Pos2; 4], anchor: Pos2, h0: f32, step: f32, before: B) -> Option<Self> {
        let d0 = handle_point(corners, anchor).distance(anchor);
        (d0 > 1e-6 && h0 > 0.0).then_some(TextResize {
            anchor,
            d0,
            h0,
            step,
            before: Some(before),
        })
    }

    /// The height for the pointer at `p`: the start height scaled by the pointer's distance from the anchor over the
    /// handle's, on the step grid.
    pub fn height_at(&self, p: Pos2) -> f32 {
        snap_height(self.h0 * p.distance(self.anchor) / self.d0, self.step)
    }

    /// The undo snapshot, the first time the drag changes the text (None after).
    pub fn take_before(&mut self) -> Option<B> {
        self.before.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    fn boxed(min: Pos2, max: Pos2) -> [Pos2; 4] {
        [min, pos2(max.x, min.y), max, pos2(min.x, max.y)]
    }

    #[test]
    fn the_handle_is_on_the_corner_farthest_from_the_anchor() {
        let c = boxed(pos2(0.0, 0.0), pos2(10.0, 2.0));
        assert_eq!(handle_point(c, pos2(0.0, 0.0)), pos2(10.0, 2.0), "left-top anchor: bottom right");
        assert_eq!(handle_point(c, pos2(10.0, 2.0)), pos2(0.0, 0.0), "right-bottom anchor: top left");
        assert_eq!(handle_point(c, pos2(5.0, 1.0)), pos2(10.0, 2.0), "centred: bottom right");
        assert!(hit(c, pos2(0.0, 0.0), pos2(10.3, 2.2), 0.5));
        assert!(!hit(c, pos2(0.0, 0.0), pos2(5.0, 1.0), 0.5));
    }

    #[test]
    fn a_drag_scales_the_height_by_the_distance_from_the_anchor_and_snaps_it() {
        let c = boxed(pos2(0.0, 0.0), pos2(4.0, 3.0));
        let d: TextResize<()> = TextResize::begin(c, pos2(0.0, 0.0), 1.0, 0.05, ()).expect("a drag");
        assert!((d.d0 - 5.0).abs() < 1e-5);
        // Twice as far from the anchor: twice as high.
        assert!((d.height_at(pos2(8.0, 6.0)) - 2.0).abs() < 1e-5);
        // 1.13 snaps to 1.15 (0.05 steps); never below one step.
        assert!((d.height_at(pos2(4.0 * 1.13, 3.0 * 1.13)) - 1.15).abs() < 1e-5);
        assert!((d.height_at(pos2(0.0, 0.0)) - 0.05).abs() < 1e-6);
        let s: TextResize<()> = TextResize::begin(c, pos2(0.0, 0.0), 8.0, 1.0, ()).expect("a drag");
        assert_eq!(s.height_at(pos2(6.0, 4.5)), 12.0, "sheet units: whole steps");
    }
}
