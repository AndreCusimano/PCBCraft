//! The board's pure data and geometry that the core needs (netlist, output, mesh3d, drc, ...), with no editor or the toolkit
//! state. The editor (`pcb/`) re-exports these.

pub mod fp_texts;
pub mod geom;
pub mod obj_hole;
pub mod origin;
pub mod props_via;
pub mod room_move;
pub mod text_style;

/// Colour a layer has until the user picks another one.
pub fn default_color(l: Layer) -> Color32 {
    match l {
        Layer::Top => DEFAULT_COLORS[0],
        Layer::Bottom => DEFAULT_COLORS[1],
        Layer::TopOverlay => DEFAULT_COLORS[2],
        Layer::BottomOverlay => DEFAULT_COLORS[3],
        Layer::MultiLayer => DEFAULT_COLORS[5],
        Layer::Mid(n) => MID_COLORS[(n.saturating_sub(1) as usize) % MID_COLORS.len()],
        Layer::Mechanical(1) => BOARD_SHAPE_COLOR,
        Layer::Mechanical(n) => MECHANICAL_COLORS[(n.saturating_sub(1) as usize) % MECHANICAL_COLORS.len()],
        Layer::TopPaste => Color32::from_rgb(0xa0, 0xa0, 0xa0),
        Layer::BottomPaste => Color32::from_rgb(0x70, 0x70, 0x70),
        Layer::TopSolder => Color32::from_rgb(0x9b, 0x59, 0xb6),
        Layer::BottomSolder => Color32::from_rgb(0x6c, 0x34, 0x83),
        Layer::KeepOut => Color32::from_rgb(0x1e, 0x7a, 0x32),
        Layer::CourtyardTop => Color32::from_rgb(0xe6, 0xc2, 0x2e),
        Layer::CourtyardBottom => Color32::from_rgb(0x9a, 0x7a, 0x10),
        Layer::AssemblyTop => Color32::from_rgb(0xc8, 0xc0, 0x60),
        Layer::AssemblyBottom => Color32::from_rgb(0x8a, 0x84, 0x40),
        Layer::RouteToolPath => Color32::from_rgb(0x00, 0xb0, 0xb0),
        Layer::BoardCutout => Color32::from_rgb(0xff, 0x98, 0x00),
        Layer::DrillGuide => Color32::from_rgb(0x8b, 0x00, 0x00),
        Layer::DrillDrawing => Color32::from_rgb(0xff, 0xd7, 0x00),
        Layer::Rooms => ROOMS_COLOR,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PcbSel {
    None,
    Fp(usize),
    /// A pad of footprint `i` (footprint index, pad index). A click on a pad selects that pad (its outline is
    /// highlighted, Properties shows the Pad form); it stays part of its footprint, so a drag, an arrow move or
    /// Space moves or turns the whole component, a double click or Tab selects the component, and Delete leaves
    /// it (see `selection::component_of`).
    Pad(usize, usize),
    Track(usize),
    /// One segment of a track (track index, segment index: points `k` to `k + 1`). A click on a track picks
    /// the segment under the pointer; Properties, delete, move, copy and Tab use it. Whole tracks stay `Track`.
    TrackSeg(usize, usize),
    Via(usize),
    Text(usize),
    // Board objects (index into the matching `Pcb` list).
    Arc(usize),
    Fill(usize),
    Region(usize),
    Line(usize),
    KeepOut(usize),
    Dimension(usize),
    Room(usize),
    /// The designator of footprint `i` (index into `Pcb::footprints`): a text of its own, selected apart from the part.
    FpDesignator(usize),
    /// A copper pour (index into `Pcb::pours`).
    Pour(usize),
    /// A mechanical hole (index into `Pcb::holes`).
    Hole(usize),
    /// A polygon pour cutout (index into `Pcb::pour_cutouts`).
    PourCutout(usize),
    /// A board note (index into `Pcb::notes`; format 28).
    Note(usize),
    /// A graphic shape (index into `Pcb::graphics`; format 28).
    Graphic(usize),
    /// A stitching area with its vias (index into `Pcb::stitch_areas`). A click on one of its vias selects the area;
    /// a double click (or Tab) reaches the via itself (see `stitch_area`).
    StitchArea(usize),
}

impl PcbSel {
    /// The track an object belongs to: the index of a whole track or of one of its segments.
    pub fn track_of(self) -> Option<usize> {
        match self {
            PcbSel::Track(t) | PcbSel::TrackSeg(t, _) => Some(t),
            _ => None,
        }
    }
}

use crate::model::Layer;
use ecolor::Color32;

/// Colours of the six layers that boards had before the full layer set: Top, Bottom, Top Overlay,
/// Bottom Overlay, Mechanical 1, Multi-Layer.
pub const DEFAULT_COLORS: [Color32; 6] = [
    Color32::from_rgb(0xff, 0x00, 0x00),
    Color32::from_rgb(0x00, 0x00, 0xff),
    Color32::from_rgb(0xff, 0xff, 0x00),
    Color32::from_rgb(0x80, 0x80, 0x00),
    Color32::from_rgb(0xff, 0x00, 0xff),
    Color32::from_rgb(0xc0, 0xc0, 0xc0),
];

pub const MID_COLORS: [Color32; 6] = [
    Color32::from_rgb(0x00, 0xc8, 0x53),
    Color32::from_rgb(0x00, 0xb8, 0xd4),
    Color32::from_rgb(0xff, 0x91, 0x00),
    Color32::from_rgb(0xae, 0xea, 0x00),
    Color32::from_rgb(0x9c, 0x27, 0xb0),
    Color32::from_rgb(0x3d, 0x5a, 0xfe),
];

pub const MECHANICAL_COLORS: [Color32; 6] = [
    Color32::from_rgb(0xff, 0x00, 0xff),
    Color32::from_rgb(0x00, 0xe5, 0xff),
    Color32::from_rgb(0xff, 0xa0, 0x00),
    Color32::from_rgb(0x76, 0xff, 0x03),
    Color32::from_rgb(0x7c, 0x4d, 0xff),
    Color32::from_rgb(0xff, 0x52, 0x52),
];

/// Default colour of Mechanical 1, the Board Shape: a dark fuchsia tending to violet.
pub const BOARD_SHAPE_COLOR: Color32 = Color32::from_rgb(0xa0, 0x20, 0xa0);

/// Default colour of the Rooms layer: bordeaux, as the rooms of a schematic sheet.
pub const ROOMS_COLOR: Color32 = Color32::from_rgb(0x8B, 0x1A, 0x2B);
pub mod lock;

pub use geom::{fp_bbox, pads_world};
