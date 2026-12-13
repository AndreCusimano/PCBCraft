//! View switcher model and icons (drawn by `canvas/hud.rs` in the bottom-left info boxes): three views with an icon and the
//! number of their key — 1 the assembly (the 3D view of the assembly that contains the board; greyed when
//! the board is in none), 2 the 2D routing view, 3 the 3D view. The active view is bright, the other
//! available one dimmer.

use super::PcbState;
use eframe::egui::{vec2, Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};

/// The three views, in key order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BoardView {
    Assembly,
    TwoD,
    ThreeD,
}

impl BoardView {
    pub const ALL: [BoardView; 3] = [BoardView::Assembly, BoardView::TwoD, BoardView::ThreeD];

    pub fn key(self) -> &'static str {
        match self {
            BoardView::Assembly => "1",
            BoardView::TwoD => "2",
            BoardView::ThreeD => "3",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            BoardView::Assembly => "Assembly (1): 3D of the assembly with this board — no assembly contains it",
            BoardView::TwoD => "2D layout (2)",
            BoardView::ThreeD => "3D view (3)",
        }
    }

    /// Whether the view can be selected for this board (view 1 needs an assembly that contains it).
    pub fn available(self, st: &PcbState) -> bool {
        match self {
            BoardView::Assembly => st.asm_available,
            BoardView::TwoD | BoardView::ThreeD => true,
        }
    }
}

/// The view a board shows now (view 1 is the assembly document's tab, never a board's).
pub fn current(st: &PcbState) -> BoardView {
    if st.view3d {
        BoardView::ThreeD
    } else {
        BoardView::TwoD
    }
}

/// Switches a board to `v` (ignored when the view is not available). 2 and 3 switch in place; 1 is
/// asked of the app (`view_req`), which activates the tab of the assembly that holds the board.
pub fn select(st: &mut PcbState, v: BoardView) {
    if !v.available(st) {
        return;
    }
    match v {
        BoardView::TwoD => st.view3d = false,
        BoardView::ThreeD => st.view3d = true,
        BoardView::Assembly => st.view_req = Some(BoardView::Assembly),
    }
}

/// Painted icons (no image assets): stacked boards, a 2D board with tracks, an isometric box.
pub fn icon(p: &Painter, c: Pos2, v: BoardView, col: Color32) {
    let s = Stroke::new(1.4_f32, col);
    let at = |x: f32, y: f32| c + vec2(x, y);
    match v {
        BoardView::Assembly => {
            // Two flat boards stacked, the lower one offset (an assembly of boards and models).
            let board = |dx: f32, dy: f32| vec![at(-8.0 + dx, dy), at(0.0 + dx, dy - 4.0), at(8.0 + dx, dy), at(0.0 + dx, dy + 4.0)];
            p.add(Shape::convex_polygon(board(2.0, 4.0), Color32::TRANSPARENT, s));
            p.add(Shape::convex_polygon(board(-2.0, -4.0), Color32::TRANSPARENT, s));
        }
        BoardView::TwoD => {
            let r = Rect::from_center_size(c, vec2(18.0, 14.0));
            p.rect_stroke(r, 1.5, s, StrokeKind::Middle);
            p.add(Shape::line(vec![at(-6.0, 3.0), at(-1.0, 3.0), at(3.0, -2.0), at(6.0, -2.0)], s));
            p.circle_filled(at(-6.0, 3.0), 1.8, col);
            p.circle_filled(at(6.0, -2.0), 1.8, col);
        }
        BoardView::ThreeD => {
            // Isometric box.
            let top = vec![at(0.0, -9.0), at(9.0, -4.5), at(0.0, 0.0), at(-9.0, -4.5)];
            p.add(Shape::closed_line(top, s));
            p.line_segment([at(-9.0, -4.5), at(-9.0, 4.5)], s);
            p.line_segment([at(9.0, -4.5), at(9.0, 4.5)], s);
            p.line_segment([at(0.0, 0.0), at(0.0, 9.0)], s);
            p.add(Shape::line(vec![at(-9.0, 4.5), at(0.0, 9.0), at(9.0, 4.5)], s));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_one_needs_an_assembly_and_two_three_switch() {
        let mut st = PcbState::new();
        assert!(!BoardView::Assembly.available(&st), "no assembly contains the board");
        assert_eq!(current(&st), BoardView::TwoD);
        select(&mut st, BoardView::ThreeD);
        assert_eq!(current(&st), BoardView::ThreeD);
        select(&mut st, BoardView::Assembly);
        assert_eq!(current(&st), BoardView::ThreeD, "view 1 stays off without an assembly");
        select(&mut st, BoardView::TwoD);
        assert_eq!(current(&st), BoardView::TwoD);
    }

    #[test]
    fn view_one_is_asked_of_the_app_and_the_board_keeps_its_view() {
        let mut st = PcbState::new();
        st.asm_available = true;
        st.view3d = true;
        select(&mut st, BoardView::Assembly);
        assert_eq!(st.view_req, Some(BoardView::Assembly), "the app activates the assembly's tab");
        assert_eq!(current(&st), BoardView::ThreeD, "the board stays in its own view");
        select(&mut st, BoardView::TwoD);
        assert_eq!(current(&st), BoardView::TwoD);
    }
}
