//! User origin (Edit > Origin) and jumps (Edit > Jump).
//!
//! Coordinates shown to the person (status bar, Properties, PnP file) are relative to the
//! *display origin* (`display_origin`): the board's bottom-left corner when the origin was not set
//! (`Pcb::origin_set` false), else `Pcb::origin` as the person picked it. Y grows UP from that
//! origin, as on a machine or a drawing; the model stores board coordinates with y down.
//! `to_user` / `from_user` convert in millimetres. The model and the MCP tools keep absolute board
//! coordinates (top-left corner, y down); only the display, the PnP file and the `"origin"` /
//! `"display_origin"` fields of `get_pcb` use the display origin.
//!
//! Set origin: `PcbState::pending_origin` is armed by the menu; the next click on the board sets
//! the origin (snapped to the grid) and Esc or a right click cancels. Reset makes the origin the
//! bottom-left corner again (`origin_set` false). Both are one undo step. The marker (a cross with
//! a circle) is drawn at the display origin, smaller while it is the corner.
//!
//! Jumps centre the view on a place (`jump_location`, `jump_component`, `jump_pad`) or zoom to a
//! net (`jump_net`, which also highlights it). They take absolute board coordinates in millimetres
//! and show the 2D board.
use crate::model::Pcb;
use crate::units::Nm;
use crate::units::Pt;
use ecolor::Color32;
use emath::{pos2, Pos2};

/// Status bar hint while the origin waits for a click.
pub const SET_HINT: &str = "Click the board to set the origin (snapped to the grid). Esc cancels.";

pub const MARK_COLOR: Color32 = Color32::from_rgb(0xff, 0xc1, 0x07);

/// The board's bottom-left corner in board nm (y down): the smallest x and the largest y of the
/// outline. A rectangle gives (0, height); a polygon uses its own bounding box.
pub fn bottom_left_corner(pcb: &Pcb) -> Pt {
    match pcb.board_bounds() {
        Some((lo, hi)) => [lo[0], hi[1]],
        // No board shape yet: the rectangle it was made with.
        None => [Nm::ZERO, pcb.board_h],
    }
}

/// The origin the coordinates are shown from, in board nm: `Pcb::origin` once the person set it
/// (Edit > Origin > Set), else the bottom-left corner of the board.
pub fn display_origin(pcb: &Pcb) -> Pt {
    if pcb.origin_set {
        pcb.origin
    } else {
        bottom_left_corner(pcb)
    }
}

/// A board point in mm relative to the display origin: x right, y UP (the origin's y minus the
/// board's y).
pub fn to_user(pcb: &Pcb, p: Pt) -> (f64, f64) {
    let o = display_origin(pcb);
    ((p[0] - o[0]).mm64(), (o[1] - p[1]).mm64())
}

/// Inverse of `to_user`: the board point (nm, rounded to 1 nm) of a point given relative to the
/// display origin with y up.
pub fn from_user(pcb: &Pcb, x: f64, y: f64) -> Pt {
    let o = display_origin(pcb);
    [o[0] + Nm::from_mm(x), o[1] - Nm::from_mm(y)]
}

/// A cursor position (board mm, as `PcbState::cursor` holds it) relative to the display origin, y up.
pub fn cursor_user(pcb: &Pcb, w: Pos2) -> Pos2 {
    let o = display_origin(pcb);
    pos2(w.x - o[0].mm(), o[1].mm() - w.y)
}

/// Sets the origin at `p` and marks it set (no undo step). Returns false when it was already there.
pub fn set_origin(pcb: &mut Pcb, p: Pt) -> bool {
    if pcb.origin_set && pcb.origin == p {
        return false;
    }
    pcb.origin = p;
    pcb.origin_set = true;
    true
}

/// Puts the origin back at the board's bottom-left corner (no undo step). Returns false when it
/// was not set.
pub fn reset_origin(pcb: &mut Pcb) -> bool {
    if !pcb.origin_set {
        return false;
    }
    pcb.origin = [Nm::ZERO; 2];
    pcb.origin_set = false;
    true
}

/// Finds a footprint by designator: exact match first, then ignoring case.
pub fn find_fp(pcb: &Pcb, designator: &str) -> Result<usize, String> {
    pcb.footprints
        .iter()
        .position(|f| f.designator == designator)
        .or_else(|| pcb.footprints.iter().position(|f| f.designator.eq_ignore_ascii_case(designator)))
        .ok_or_else(|| format!("The board has no component called {designator}"))
}
