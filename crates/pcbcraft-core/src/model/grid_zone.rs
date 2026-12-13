//! Grid zones of the board (Grid Manager). Each zone is a grid with its own step, origin and colour, drawn and
//! snapped only inside its area. The list order is the priority: the first enabled zone whose area holds the
//! cursor is the grid in use; outside every area the board's global grid (`Pcb::grid`) is used.

use crate::units::{Nm, Pt};
use serde::{Deserialize, Serialize};

/// Cartesian grid (X and Y steps) or polar grid (concentric circles at the radial step, rays at the angular step).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GridKind {
    #[default]
    Cartesian,
    Polar,
}

/// Where a zone's grid applies.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub enum GridArea {
    /// The whole board.
    #[default]
    Board,
    /// The rectangle between two opposite corners (board nm, model coordinates).
    Rect { a: Pt, b: Pt },
    /// The outline of a board room, by its name.
    Room(String),
}

/// One grid zone. `step` is the X step (Cartesian) or the radial step (Polar); `step_y` the Y step (Cartesian);
/// `angle_deg` the angular step (Polar). `origin` None = the board's grid origin (the polar centre).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GridZone {
    pub on: bool,
    pub name: String,
    pub kind: GridKind,
    pub step: Nm,
    pub step_y: Nm,
    pub angle_deg: f32,
    pub color: [u8; 4],
    pub area: GridArea,
    pub origin: Option<Pt>,
}

impl GridZone {
    /// A new zone with the given name and kind, enabled, 1 mm steps, 15 degrees for polar, the whole board
    /// and the board origin.
    pub fn new(name: &str, kind: GridKind) -> Self {
        GridZone {
            on: true,
            name: name.into(),
            kind,
            step: Nm::from_mm(1.0),
            step_y: Nm::from_mm(1.0),
            angle_deg: 15.0,
            color: [0x6a, 0xb0, 0xff, 0xa0],
            area: GridArea::Board,
            origin: None,
        }
    }
}
