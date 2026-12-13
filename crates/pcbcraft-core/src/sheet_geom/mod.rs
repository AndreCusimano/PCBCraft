//! The schematic's pure data and geometry: what the core (netlist, output, interop, ...) needs of a sheet, with
//! no editor or the toolkit state. The editor (`sheet/`) re-exports these, and keeps the drawing and the Properties panels.

pub mod connect;
pub mod flag;
pub mod geom;
pub mod highlight;
pub mod multipart;
pub mod obj_directive;
pub mod obj_kind;
pub mod obj_point;
pub mod part_text;
pub mod port_io;
pub mod props_part_pins;
pub mod reroute;
pub mod sheet_links;
pub mod symbol_swap;
pub mod text_style;
pub mod title_block;

use crate::model::Sheet;
use emath::{vec2, Pos2, Rect};
pub use geom::{p2, pins_world, quarter_turns, rot_deg_v, world_bbox};
pub use obj_point::{port_ends, port_outline_at};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sel {
    None,
    Part(usize),
    Wire(usize),
    Label(usize),
    Junction(usize),
    NoErc(usize),
    ParamSet(usize),
    DiffPairMark(usize),
    Port(usize),
    OffSheet(usize),
    Bus(usize),
    BusEntry(usize),
    SheetSymbol(usize),
    /// (sheet symbol, entry)
    SheetEntry(usize, usize),
    Text(usize),
    Note(usize),
    Drawing(usize),
    /// The designator or the comment of a part (part index): selected and moved apart from the part.
    PartText(usize, part_text::PartTextKind),
}

/// Size of one sheet unit in millimetres (10 mil).
pub const UNIT_MM: f32 = 0.254;
pub mod sym_icon;

/// The paper of a sheet in sheet units. `k` is the scale of its template (`model::tpl_scale`, 1 without one):
/// the paper keeps its size on paper, so a sheet whose U is larger has fewer sheet units across it.
pub fn paper_rect(sheet: &Sheet, k: f32) -> Rect {
    let (w, h) = sheet.paper_size_mm();
    Rect::from_min_size(Pos2::ZERO, vec2(w / UNIT_MM * k, h / UNIT_MM * k))
}
