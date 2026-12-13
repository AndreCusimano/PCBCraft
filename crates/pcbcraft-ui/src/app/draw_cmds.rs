//! The drawing commands every canvas offers, in one order and with one set of icons: the schematic, the board, the
//! symbol mini canvas, the footprint mini canvas and the Power Ports & Directives canvas all list `ALL` in their
//! drawing drop-down, painted by `paint`.
//!
//! Several older commands are folded into these:
//! - **Line** is a polyline: each click adds a corner; Esc, right click or a double click ends it (two points = a
//!   plain line); a click on the first point closes it into a polygon. A closed line can be filled (Properties), and
//!   on a board copper layer a filled closed line is a solid region.
//! - **Rectangle** has a corner radius in its Properties (0 = square corners): the round rectangle is the same
//!   command. On a board copper layer a filled rectangle is a fill.
//!
//! A canvas that cannot hold one of the shapes yet shows its entry greyed (`supported` of the canvas).

use super::toolbar::obj_icon;
use crate::pcb::obj_shapes::ShapeTool;
use crate::pcb::PcbTool;
use crate::route::CornerStyle;
use crate::sheet::{ObjTool, Tool};
use eframe::egui::{vec2, Painter, Pos2, Rect};

/// One drawing command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DrawCmd {
    Line,
    Rect,
    Arc,
    EllArc,
    Circle,
    Ellipse,
    Bezier,
    Image,
}

/// The commands in drop-down order.
pub const ALL: [DrawCmd; 8] = [
    DrawCmd::Line,
    DrawCmd::Rect,
    DrawCmd::Arc,
    DrawCmd::EllArc,
    DrawCmd::Circle,
    DrawCmd::Ellipse,
    DrawCmd::Bezier,
    DrawCmd::Image,
];

impl DrawCmd {
    /// The name of the entry in every drop-down.
    pub fn name(self) -> &'static str {
        match self {
            DrawCmd::Line => "Line",
            DrawCmd::Rect => "Rectangle",
            DrawCmd::Arc => "Arc",
            DrawCmd::EllArc => "Elliptical Arc",
            DrawCmd::Circle => "Circle",
            DrawCmd::Ellipse => "Ellipse",
            DrawCmd::Bezier => "Bezier",
            DrawCmd::Image => "Image",
        }
    }

    /// The schematic object tool whose painted icon the command shows (the icons of `toolbar::obj_icon`).
    pub fn icon_tool(self) -> ObjTool {
        match self {
            DrawCmd::Line => ObjTool::Line,
            DrawCmd::Rect => ObjTool::Rect,
            DrawCmd::Arc => ObjTool::Arc,
            DrawCmd::EllArc => ObjTool::EllArc,
            DrawCmd::Circle => ObjTool::FullCircle,
            DrawCmd::Ellipse => ObjTool::Ellipse,
            DrawCmd::Bezier => ObjTool::Bezier,
            DrawCmd::Image => ObjTool::Picture,
        }
    }
}

impl DrawCmd {
    /// The schematic tool that runs the command (the schematic's "Graphics" group).
    pub fn sheet_tool(self) -> Tool {
        Tool::Obj(match self {
            DrawCmd::Line => ObjTool::Line,
            DrawCmd::Rect => ObjTool::Rect,
            DrawCmd::Arc => ObjTool::Arc,
            DrawCmd::EllArc => ObjTool::EllArc,
            DrawCmd::Circle => ObjTool::FullCircle,
            DrawCmd::Ellipse => ObjTool::Ellipse,
            DrawCmd::Bezier => ObjTool::Bezier,
            DrawCmd::Image => ObjTool::Picture,
        })
    }

    /// The board tool that runs the command (the board's "Line/Graphics" group). The arc is the board arc (copper or
    /// any other layer); the other shapes are board graphics (`obj_shapes`), the line the board's graphic lines.
    pub fn board_tool(self) -> PcbTool {
        match self {
            DrawCmd::Line => PcbTool::Line,
            DrawCmd::Rect => PcbTool::Shape(ShapeTool::Rect),
            DrawCmd::Arc => PcbTool::Arc,
            DrawCmd::EllArc => PcbTool::Shape(ShapeTool::EllArc),
            DrawCmd::Circle => PcbTool::Shape(ShapeTool::Circle),
            DrawCmd::Ellipse => PcbTool::Shape(ShapeTool::Ellipse),
            DrawCmd::Bezier => PcbTool::Shape(ShapeTool::Bezier),
            DrawCmd::Image => PcbTool::Shape(ShapeTool::Image),
        }
    }
}

/// The corner modes of the Line tool on every canvas, in the order Shift+Space steps through them: any angle (the
/// default), 90 degrees, 45 degrees. Space flips which way the corner of the 90 and 45 degree modes goes.
pub fn next_line_corners(c: CornerStyle) -> CornerStyle {
    match c {
        CornerStyle::Any | CornerStyle::ArcAny => CornerStyle::Orthogonal90,
        CornerStyle::Orthogonal90 => CornerStyle::Diagonal45,
        CornerStyle::Diagonal45 | CornerStyle::Arc45 => CornerStyle::Any,
    }
}

/// The corner the Line tool puts between its last corner `last` and the pointer `p` in corner mode `c` (`flip`: the
/// other way round, Space). None when the way needs none (any angle, or already on the mode's angles).
pub fn line_corner(last: Pos2, p: Pos2, c: CornerStyle, flip: bool) -> Option<Pos2> {
    crate::route::modes::corner_point([last.x as f64, last.y as f64], [p.x as f64, p.y as f64], c, flip).map(|q| Pos2::new(q[0] as f32, q[1] as f32))
}

/// Paints the icon of `cmd` centred on `c` (nominal size, as the tool bar tiles draw icons).
pub fn paint(p: &Painter, c: Pos2, cmd: DrawCmd) {
    obj_icon(p, Rect::from_center_size(c, vec2(22.0, 22.0)), cmd.icon_tool());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_commands_keep_the_agreed_order() {
        let names: Vec<_> = ALL.iter().map(|c| c.name()).collect();
        assert_eq!(names, ["Line", "Rectangle", "Arc", "Elliptical Arc", "Circle", "Ellipse", "Bezier", "Image"]);
    }

    #[test]
    fn every_command_has_a_tool_on_both_canvases() {
        let sheet: Vec<_> = ALL.iter().map(|c| c.sheet_tool()).collect();
        assert_eq!(sheet[0], Tool::Obj(ObjTool::Line));
        assert_eq!(sheet[1], Tool::Obj(ObjTool::Rect));
        let board: Vec<_> = ALL.iter().map(|c| c.board_tool()).collect();
        assert_eq!(board[0], PcbTool::Line);
        assert_eq!(board[1], PcbTool::Shape(ShapeTool::Rect));
        // No two commands run the same tool.
        for (i, a) in board.iter().enumerate() {
            assert!(!board[i + 1..].contains(a), "{a:?} twice");
            assert!(!sheet[i + 1..].contains(&sheet[i]));
        }
    }

    #[test]
    fn shift_space_steps_through_the_line_corner_modes() {
        let mut c = CornerStyle::Any;
        let mut seen = vec![];
        for _ in 0..3 {
            c = next_line_corners(c);
            seen.push(c);
        }
        assert_eq!(seen, [CornerStyle::Orthogonal90, CornerStyle::Diagonal45, CornerStyle::Any]);
        let (a, b) = (Pos2::new(0.0, 0.0), Pos2::new(10.0, 4.0));
        assert_eq!(line_corner(a, b, CornerStyle::Any, false), None);
        assert_eq!(line_corner(a, b, CornerStyle::Orthogonal90, false), Some(Pos2::new(10.0, 0.0)));
        assert_eq!(line_corner(a, b, CornerStyle::Orthogonal90, true), Some(Pos2::new(0.0, 4.0)));
        assert_eq!(line_corner(a, b, CornerStyle::Diagonal45, false), Some(Pos2::new(4.0, 4.0)));
    }
}
