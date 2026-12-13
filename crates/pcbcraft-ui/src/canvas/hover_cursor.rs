//! Pointer cursors over the handles and the selected objects, shared by both editors (Select tool only).
//!
//! The choice is made by these pure functions; the editors call `ui.ctx().set_cursor_icon` with the result, only
//! while the canvas is hovered. Drags do not go through here: a drag keeps the cursor it started with.

use eframe::egui::CursorIcon;

/// Tangent of 22.5 degrees: a direction closer to an axis than this reads as that axis.
const TAN_22_5: f32 = 0.414_213_56;

/// The resize cursor of a handle that moves along `dir` (a vector; only its direction matters, not its sign).
/// Horizontal and vertical directions give the two resize arrows; in between, the diagonal by its slope in screen
/// coordinates (y down): `\` (top-left to bottom-right) is NwSe, `/` is NeSw. A zero vector gives the move cross.
pub fn handle_cursor(dir: [f32; 2]) -> CursorIcon {
    let (ax, ay) = (dir[0].abs(), dir[1].abs());
    if ax == 0.0 && ay == 0.0 {
        return CursorIcon::AllScroll;
    }
    if ay <= ax * TAN_22_5 {
        CursorIcon::ResizeHorizontal
    } else if ax <= ay * TAN_22_5 {
        CursorIcon::ResizeVertical
    } else if dir[0] * dir[1] > 0.0 {
        CursorIcon::ResizeNwSe
    } else {
        CursorIcon::ResizeNeSw
    }
}

/// The cursor of a vertex handle, given the directions from the vertex to its neighbours along the path (zero-length
/// ones are ignored). The end of a path (one neighbour) moves along its segment: that segment's resize cursor. A corner
/// or a vertex in the middle of a path (two or more segments) moves in any direction: the all-scroll cross.
pub fn vertex_cursor(dirs: &[[f32; 2]]) -> CursorIcon {
    let live: Vec<[f32; 2]> = dirs.iter().copied().filter(|d| d[0] != 0.0 || d[1] != 0.0).collect();
    match live.as_slice() {
        [d] => handle_cursor(*d),
        _ => CursorIcon::AllScroll,
    }
}

/// The cursor over the body of an object where a press drags the selection: the move cross for a selected object.
/// None for an object that is not selected (a press there selects it, no drag).
pub fn body_cursor(selected: bool) -> Option<CursorIcon> {
    selected.then_some(CursorIcon::Move)
}

/// The cursor of a hover: a handle wins over the body under it.
pub fn hover_cursor(handle: Option<CursorIcon>, body_selected: bool) -> Option<CursorIcon> {
    handle.or_else(|| body_cursor(body_selected))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn horizontal_and_vertical_handles_get_the_resize_arrows() {
        assert_eq!(handle_cursor([10.0, 0.0]), CursorIcon::ResizeHorizontal);
        assert_eq!(handle_cursor([-3.0, 0.5]), CursorIcon::ResizeHorizontal, "a near-horizontal direction");
        assert_eq!(handle_cursor([0.0, -7.0]), CursorIcon::ResizeVertical);
        assert_eq!(handle_cursor([0.4, 9.0]), CursorIcon::ResizeVertical, "a near-vertical direction");
    }

    #[test]
    fn diagonal_handles_follow_the_slope_on_screen() {
        assert_eq!(handle_cursor([1.0, 1.0]), CursorIcon::ResizeNwSe, "top-left to bottom-right");
        assert_eq!(handle_cursor([-2.0, -2.0]), CursorIcon::ResizeNwSe, "the sign does not matter");
        assert_eq!(handle_cursor([1.0, -1.0]), CursorIcon::ResizeNeSw, "bottom-left to top-right");
        assert_eq!(handle_cursor([-5.0, 5.0]), CursorIcon::ResizeNeSw);
    }

    #[test]
    fn zero_direction_gets_the_move_cross() {
        assert_eq!(handle_cursor([0.0, 0.0]), CursorIcon::AllScroll);
    }

    #[test]
    fn a_path_end_follows_its_segment_and_a_corner_is_all_scroll() {
        // End of a horizontal segment: the neighbour lies to the right.
        assert_eq!(vertex_cursor(&[[20.0, 0.0]]), CursorIcon::ResizeHorizontal);
        // End of a vertical segment, with a zero-length duplicate beside it.
        assert_eq!(vertex_cursor(&[[0.0, 0.0], [0.0, -4.0]]), CursorIcon::ResizeVertical);
        // Corner: two segments at right angles.
        assert_eq!(vertex_cursor(&[[20.0, 0.0], [0.0, 20.0]]), CursorIcon::AllScroll);
        // Middle of a straight run is a vertex of two segments too.
        assert_eq!(vertex_cursor(&[[-20.0, 0.0], [20.0, 0.0]]), CursorIcon::AllScroll);
        assert_eq!(vertex_cursor(&[]), CursorIcon::AllScroll);
    }

    #[test]
    fn a_selected_body_gets_the_move_cursor_and_an_unselected_one_none() {
        assert_eq!(body_cursor(true), Some(CursorIcon::Move));
        assert_eq!(body_cursor(false), None);
    }

    #[test]
    fn a_handle_wins_over_the_body_and_the_body_needs_selection() {
        assert_eq!(hover_cursor(Some(CursorIcon::ResizeVertical), true), Some(CursorIcon::ResizeVertical));
        assert_eq!(hover_cursor(None, true), Some(CursorIcon::Move));
        assert_eq!(hover_cursor(None, false), None);
    }
}
