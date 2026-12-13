//! Reference to one copper-bearing (or other) object on a board, shared by connectivity, the
//! layer-polygon geometry, DRC and routing. Indexes point into the `Pcb` lists at the time the
//! reference was made; recompute after edits.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BoardItem {
    /// Pad `pad` (index into the footprint definition's `pads`) of footprint `fp`.
    Pad {
        fp: usize,
        pad: usize,
    },
    /// Segment `seg` (points[seg]..points[seg+1]) of track `track`.
    TrackSeg {
        track: usize,
        seg: usize,
    },
    Via(usize),
    Arc(usize),
    Fill(usize),
    Region(usize),
    /// A filled copper pour, index into `Pcb::pours` when it exists.
    Pour(usize),
    Text(usize),
    Line(usize),
    KeepOut(usize),
    /// Board outline (edge), for edge-clearance checks.
    Outline,
}
