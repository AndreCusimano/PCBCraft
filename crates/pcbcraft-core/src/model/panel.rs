//! Panelization: a panel document holds `board_arrays` (copies of board documents) and
//! the panel features (rails, breakaways between the copies, fiducials, tooling holes). The panel
//! outline is the panel document's own `Pcb::outline` (or its `board_w` x `board_h` rectangle).
//! `board::panel::flatten` turns a panel into one board that the outputs read.

use crate::units::{Nm, Pt};
use serde::{Deserialize, Serialize};

/// Name prefix of the footprint definitions that panel features are placed with. Outputs that
/// list placed parts (pick-and-place) leave footprints with these names out.
pub const FEATURE_PREFIX: &str = "Panel ";

/// One array of copies of a board document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardArray {
    /// Id of the board document (`DocKind::Pcb`) that is copied.
    pub source: u64,
    /// Lower-left corner of the first copy's bounding box, in panel coordinates.
    pub origin: Pt,
    /// Copies along x (columns) and along y (rows); at least 1 each.
    pub cols: u32,
    pub rows: u32,
    /// Step between neighbouring copies: [x per column, y per row].
    pub pitch: [Nm; 2],
    /// Rotation of every copy, in degrees, about its own bounding-box corner.
    #[serde(default)]
    pub rot_deg: f32,
    /// Mirror every copy left to right (its top and bottom sides swap).
    #[serde(default)]
    pub mirror: bool,
}

/// Material left at the panel edge, outside the array. Zero = no rail on that side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rails {
    pub top: Nm,
    pub bottom: Nm,
    pub left: Nm,
    pub right: Nm,
}

/// Perforation along a tab's break line: holes of `hole` diameter, at most `pitch` apart.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MouseBites {
    pub hole: Nm,
    pub pitch: Nm,
}

/// How two neighbouring copies stay joined until they are broken out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Breakaway {
    /// Solid bridges of `width` along the gap, `count` of them spread evenly; the rest of the gap
    /// is routed away. `mouse_bites` perforates the break line between the bridges.
    Tab {
        width: Nm,
        count: u32,
        #[serde(default)]
        mouse_bites: Option<MouseBites>,
    },
    /// The boards meet along a V-score line in the middle of the gap, leaving `web` of material.
    VScore { web: Nm },
}

/// The gap between two neighbouring copies of an array, with its breakaway.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gap {
    /// Index into `Pcb::board_arrays`.
    pub array: usize,
    /// True: the gap between columns `index` and `index + 1`; false: between rows.
    pub vertical: bool,
    pub index: u32,
    pub kind: Breakaway,
}

/// Fiducial mark: a round copper pad with a mask opening of `mask_open` diameter.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fiducial {
    pub pos: Pt,
    pub dia: Nm,
    pub mask_open: Nm,
}

/// Tooling hole: a non-plated hole of `dia` diameter.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolingHole {
    pub pos: Pt,
    pub dia: Nm,
}

/// Panel features of a panel document.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Panel {
    #[serde(default)]
    pub rails: Rails,
    #[serde(default)]
    pub gaps: Vec<Gap>,
    #[serde(default)]
    pub fiducials: Vec<Fiducial>,
    #[serde(default)]
    pub tooling_holes: Vec<ToolingHole>,
}
