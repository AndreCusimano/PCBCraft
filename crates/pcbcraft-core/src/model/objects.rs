//! Board objects beyond footprints, tracks, vias and strings: arcs, fills, regions, graphic lines,
//! keep-outs, dimensions and rooms. Behaviour lives in `pcb/`.

use super::{board_ext::is_false, DimUnits, HoleFab, HoleShape, Layer, NetId, PadConnect, PourFill};
use crate::units::{Nm, Pt};
use serde::{Deserialize, Serialize};

/// Area of a negative plane layer given to one net. Areas not covered by
/// a split belong to the layer's `plane_net`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaneSplit {
    pub layer: Layer,
    pub net: NetId,
    pub outline: Vec<Pt>,
}

/// Arc on any layer. On a copper layer it carries a net like a track.
/// Angles in degrees, counter-clockwise from +x in board coordinates; the arc runs from
/// `start_deg` to `end_deg` (end > start; a full circle is 0..360).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardArc {
    pub layer: Layer,
    #[serde(default)]
    pub net: NetId,
    pub center: Pt,
    pub radius: Nm,
    pub start_deg: f32,
    pub end_deg: f32,
    pub width: Nm,
    /// Protected from edits like a locked track (no format change: older files read false).
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

/// Solid rectangle (copper or other layer), corners `min`/`max` before rotation about its centre.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fill {
    pub layer: Layer,
    #[serde(default)]
    pub net: NetId,
    pub min: Pt,
    pub max: Pt,
    #[serde(default)]
    pub rot_deg: f32,
    /// Protected from edits (format 36).
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

/// Solid polygon (copper or other layer) with optional holes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub layer: Layer,
    #[serde(default)]
    pub net: NetId,
    pub outline: Vec<Pt>,
    #[serde(default)]
    pub cutouts: Vec<Vec<Pt>>,
    /// Tag of a region the program generated (`"teardrop"`), so it can be replaced or removed.
    #[serde(default)]
    pub generated: Option<String>,
    /// Protected from edits like a locked track (no format change: older files read false).
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

/// Straight graphic line on a non-copper layer (mechanical, overlay, ...).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardLine {
    pub layer: Layer,
    pub a: Pt,
    pub b: Pt,
    pub width: Nm,
    /// Protected from edits like a locked track (no format change: older files read false).
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

/// What a keep-out forbids inside its outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeepOutRules {
    pub tracks: bool,
    pub vias: bool,
    pub pads: bool,
    pub copper_pours: bool,
    pub components: bool,
}

impl Default for KeepOutRules {
    fn default() -> Self {
        KeepOutRules {
            tracks: true,
            vias: true,
            pads: true,
            copper_pours: true,
            components: false,
        }
    }
}

/// Keep-out area. `layer: None` means every layer (the Keep-Out layer); `Some(l)` one layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeepOut {
    pub layer: Option<Layer>,
    pub outline: Vec<Pt>,
    #[serde(default)]
    pub rules: KeepOutRules,
    /// Protected from edits like a locked track (no format change: older files read false).
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

/// Linear dimension between `a` and `b`, drawn `offset` away from the measured line
/// (positive = to the left of a→b). `text: None` shows the measured length in mm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dimension {
    pub layer: Layer,
    pub a: Pt,
    pub b: Pt,
    pub offset: Nm,
    pub text_height: Nm,
    pub line_width: Nm,
    #[serde(default)]
    pub text: Option<String>,
    /// Units of the measured length (format 36; mm before).
    #[serde(default)]
    pub units: DimUnits,
    /// Decimals of the measured length (format 36).
    #[serde(default = "dim_precision")]
    pub precision: u8,
    /// Protected from edits like a locked track (no format change: older files read false).
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

fn dim_precision() -> u8 {
    2
}

/// Room: a named area that groups components (by footprint uid).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Room {
    pub name: String,
    /// The side the room is placed on: true for Bottom, false for Top. The room itself is on the Rooms layer.
    #[serde(default)]
    pub bottom: bool,
    pub outline: Vec<Pt>,
    #[serde(default)]
    pub components: Vec<u64>,
    /// Schematic sheet this room was generated from (Project Options > Class Generation > Generate Rooms),
    /// one room per instance of the sheet; "" for a room drawn by hand. Update PCB adds, updates and removes
    /// the rooms that have a sheet.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sheet: String,
    /// Protected from edits like a locked track (no format change: older files read false).
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

/// One filled area of a pour: outer ring and holes (board nm).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct PourPoly {
    pub outer: Vec<Pt>,
    #[serde(default)]
    pub holes: Vec<Vec<Pt>>,
}

/// Copper pour (polygon pour): its outline, net and settings; `filled` is the computed copper
/// (recomputed by `board::pour::fill_all`, saved so outputs don't need to refill).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pour {
    pub name: String,
    pub layer: Layer,
    pub net: NetId,
    pub outline: Vec<Pt>,
    /// Fill order: lower first.
    #[serde(default)]
    pub priority: u32,
    /// Remove islands with no pad of the pour's net.
    #[serde(default = "yes")]
    pub remove_islands: bool,
    /// Islands smaller than this (mm²) are removed.
    #[serde(default)]
    pub min_area_mm2: f64,
    /// Remove dead copper: islands that touch no other copper of their net are dropped at each refill.
    #[serde(default)]
    pub remove_dead: bool,
    #[serde(default)]
    pub filled: Vec<PourPoly>,
    /// Solid, hatched or no copper (format 36).
    #[serde(default, skip_serializing_if = "PourFill::is_solid")]
    pub fill_mode: PourFill,
    /// How pads and vias of the pour's net join it, over the Plane / Polygon Connect rule (format 36).
    #[serde(default, skip_serializing_if = "PadConnect::is_rule")]
    pub pad_connect: PadConnect,
    /// Protected from edits like a locked track (no format change: older files read false).
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

fn yes() -> bool {
    true
}

/// Differential pair: two nets routed together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiffPair {
    pub name: String,
    pub positive: NetId,
    pub negative: NetId,
}

/// A signal path between two pins through series parts (resistors, capacitors): "U1.5 → R3 → U2.7".
/// Its length is the sum of the copper of the nets it crosses between `from` and `to`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct XSignal {
    pub name: String,
    /// (designator, pad number) of the start and end pins.
    pub from: (String, String),
    pub to: (String, String),
    /// Length group this signal belongs to (name; empty = none).
    #[serde(default)]
    pub group: String,
}

/// Matched-length group: nets that must have the same length within the MatchedLengths tolerance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LengthGroup {
    pub name: String,
    pub nets: Vec<NetId>,
    /// Target length in mm; 0 = the longest net of the group.
    #[serde(default)]
    pub target_mm: f64,
}

/// Component class: a named group of components (by designator), usable in rule scopes and rooms.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComponentClass {
    pub name: String,
    pub members: Vec<String>,
}

/// A test point: a pad (designator + pad number) or a via (designator empty, `pad` = via index as
/// text), probed from `bottom` or top.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TestPoint {
    pub designator: String,
    pub pad: String,
    pub bottom: bool,
}

/// Mechanical hole through the board, not plated (NPTH): a round drill with no copper and no net
/// (Place > Hole; format 28). It goes to the NPTH drill file and cuts the board in 3D.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardHole {
    pub pos: Pt,
    /// Drill diameter (slot width for a slot).
    pub diameter: Nm,
    /// Round or slot (format 36).
    #[serde(default, skip_serializing_if = "HoleShape::is_round")]
    pub shape: HoleShape,
    /// Tolerance, plating, when it is drilled, keep-out ring (format 36).
    #[serde(default)]
    pub fab: HoleFab,
    /// Net of a plated hole (e.g. a mounting hole to ground); `NetId::NONE` otherwise (format 36).
    #[serde(default)]
    pub net: NetId,
    /// Protected from edits (format 36).
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

/// Note placed on the board (Place > Note; format 28): a box with wrapped text, like a schematic note.
/// It is shown in the editor and listed in the Notes tab of the Messages panel, but never plotted (Gerber, PDF, 3D, prints).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardNote {
    pub min: Pt,
    pub max: Pt,
    pub text: String,
    /// Anchor of the text block in the box, colour, size and font (None = defaults).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<super::TextStyle>,
    /// Protected from edits like a locked track (no format change: older files read false).
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

/// Graphic shape on one layer (Place > Line/Graphics; format 28), the board twin of `SchDrawing`.
/// `width` is the stroke width; `filled` shapes are solid on their layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardGraphic {
    pub layer: Layer,
    pub width: Nm,
    pub shape: BoardShapeKind,
    /// Protected from edits like a locked track (no format change: older files read false).
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

/// Geometry of a `BoardGraphic`. Angles in degrees, counter-clockwise as `BoardArc`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum BoardShapeKind {
    Circle {
        c: Pt,
        r: Nm,
        filled: bool,
    },
    Ellipse {
        c: Pt,
        rx: Nm,
        ry: Nm,
        filled: bool,
    },
    EllArc {
        c: Pt,
        rx: Nm,
        ry: Nm,
        start_deg: f32,
        end_deg: f32,
    },
    /// A box; `r` is the corner radius (0 = square corners, at most half the shorter side). `r` is new in
    /// format 2 of the board graphics, so files saved before it read 0.
    Rect {
        min: Pt,
        max: Pt,
        filled: bool,
        #[serde(default)]
        r: Nm,
    },
    RoundRect {
        min: Pt,
        max: Pt,
        r: Nm,
        filled: bool,
    },
    Polygon {
        points: Vec<Pt>,
        filled: bool,
    },
    /// Cubic Bezier chain: 4 points for the first segment, then 3 more per segment (as `SchDrawing::Bezier`).
    Bezier {
        points: Vec<Pt>,
    },
    /// A picture (PNG or JPEG, format 34) in the box `min`..`max` on the graphic's layer. `data` is the base64 of the
    /// file's bytes, `px` its size, `rot` the clockwise quarter turns of the picture in the box. Drawn in the 2D
    /// view and the PDF and SVG prints; never exported to Gerber.
    Image {
        min: Pt,
        max: Pt,
        #[serde(default)]
        rot: u8,
        #[serde(default = "picture_keeps_shape")]
        keep_aspect: bool,
        #[serde(default)]
        px: [u32; 2],
        #[serde(default)]
        name: String,
        #[serde(default)]
        data: String,
        #[serde(default)]
        border: bool,
    },
}

/// The default of a picture's Keep aspect: on.
fn picture_keeps_shape() -> bool {
    true
}

/// Polygon Pour Cutout (format 28): an outline on one copper layer that every pour on that layer
/// leaves empty. `Layer::MultiLayer` means every copper layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PourCutout {
    pub layer: Layer,
    pub points: Vec<Pt>,
    /// Protected from edits like a locked track (no format change: older files read false).
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

impl PourCutout {
    /// True when the cutout is on copper layer `l`: its own layer, or every copper layer for Multi-Layer.
    pub fn on_layer(&self, l: Layer) -> bool {
        self.layer == l || (self.layer == Layer::MultiLayer && l.is_copper())
    }
}

/// The outline of a box `a`..`b` (mm) with corners of radius `r` (mm, clamped to half the shorter side), drawn
/// clockwise on screen from the top-left corner. With `r` 0 the four corners of the box.
pub fn rounded_box_pts(a: [f64; 2], b: [f64; 2], r: f64) -> Vec<[f64; 2]> {
    let r = r.min((b[0] - a[0]) / 2.0).min((b[1] - a[1]) / 2.0).max(0.0);
    if r <= 0.0 {
        return vec![a, [b[0], a[1]], b, [a[0], b[1]]];
    }
    // Corner arcs in drawing order: top-left, top-right, bottom-right, bottom-left.
    let corners = [
        ([a[0] + r, a[1] + r], 180.0),
        ([b[0] - r, a[1] + r], 270.0),
        ([b[0] - r, b[1] - r], 0.0),
        ([a[0] + r, b[1] - r], 90.0),
    ];
    corners.into_iter().flat_map(|(c, start)| ellipse_pts(c, r, r, start, start + 90.0)).collect()
}

/// Samples per full turn of a circle or ellipse outline.
const CIRCLE_STEPS: usize = 72;
/// Samples per Bezier segment.
const BEZIER_STEPS: usize = 16;

impl BoardShapeKind {
    /// True for the shapes drawn as a solid area (`filled`); lines and curves are never filled.
    pub fn is_filled(&self) -> bool {
        matches!(
            self,
            BoardShapeKind::Circle { filled: true, .. }
                | BoardShapeKind::Ellipse { filled: true, .. }
                | BoardShapeKind::Rect { filled: true, .. }
                | BoardShapeKind::RoundRect { filled: true, .. }
                | BoardShapeKind::Polygon { filled: true, .. }
                | BoardShapeKind::Image { .. }
        )
    }

    /// The outline sampled in board millimetres (y down, as the board), and whether it is closed.
    /// Circles, ellipses and round rectangles are polygons of many short chords.
    pub fn outline_mm(&self) -> (Vec<[f64; 2]>, bool) {
        let mm = |p: &Pt| [p[0].mm64(), p[1].mm64()];
        match self {
            BoardShapeKind::Circle { c, r, .. } => (ellipse_pts(mm(c), r.mm64(), r.mm64(), 0.0, 360.0), true),
            BoardShapeKind::Ellipse { c, rx, ry, .. } => (ellipse_pts(mm(c), rx.mm64(), ry.mm64(), 0.0, 360.0), true),
            BoardShapeKind::EllArc { c, rx, ry, start_deg, end_deg } => {
                let (a0, a1) = sweep(*start_deg as f64, *end_deg as f64);
                (ellipse_pts(mm(c), rx.mm64(), ry.mm64(), a0, a1), false)
            }
            BoardShapeKind::Rect { min, max, r, .. } => (rounded_box_pts(mm(min), mm(max), r.mm64()), true),
            BoardShapeKind::Image { min, max, .. } => (vec![mm(min), [mm(max)[0], mm(min)[1]], mm(max), [mm(min)[0], mm(max)[1]]], true),
            BoardShapeKind::RoundRect { min, max, r, .. } => (rounded_box_pts(mm(min), mm(max), r.mm64()), true),
            BoardShapeKind::Polygon { points, .. } => (points.iter().map(mm).collect(), true),
            BoardShapeKind::Bezier { points } => {
                let p: Vec<[f64; 2]> = points.iter().map(mm).collect();
                let mut out = vec![];
                let mut i = 0;
                while i + 3 < p.len() {
                    let from = if i == 0 { 0 } else { 1 };
                    for k in from..=BEZIER_STEPS {
                        out.push(cubic_at(&p[i..i + 4], k as f64 / BEZIER_STEPS as f64));
                    }
                    i += 3;
                }
                (out, false)
            }
        }
    }

    /// Bounding box of the outline in board millimetres: (min, max). None for an empty shape.
    pub fn bbox_mm(&self) -> Option<([f64; 2], [f64; 2])> {
        let (pts, _) = self.outline_mm();
        let first = *pts.first()?;
        Some(pts.iter().fold((first, first), |(lo, hi), q| {
            ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])])
        }))
    }

    /// Moves every point by `d`.
    pub fn translate(&mut self, d: Pt) {
        let mv = |p: &mut Pt| {
            p[0] = Nm(p[0].0 + d[0].0);
            p[1] = Nm(p[1].0 + d[1].0);
        };
        match self {
            BoardShapeKind::Circle { c, .. } | BoardShapeKind::Ellipse { c, .. } | BoardShapeKind::EllArc { c, .. } => mv(c),
            BoardShapeKind::Rect { min, max, .. } | BoardShapeKind::RoundRect { min, max, .. } | BoardShapeKind::Image { min, max, .. } => {
                mv(min);
                mv(max);
            }
            BoardShapeKind::Polygon { points, .. } | BoardShapeKind::Bezier { points } => points.iter_mut().for_each(mv),
        }
    }

    /// Turns the shape by `deg` about `c` (the sign of `selection::turn_pt`). Ellipses swap their radii on an
    /// odd quarter turn; arc angles move with the shape. Boxes are re-normalised (exact for quarter turns).
    pub fn turn_about(&mut self, c: Pt, deg: f32) {
        let turn = |p: &mut Pt| *p = rotate_pt(*p, c, deg);
        let quarter = deg / 90.0;
        let odd_quarter = (quarter - quarter.round()).abs() < 1e-4 && (quarter.round() as i64).rem_euclid(2) == 1;
        match self {
            BoardShapeKind::Circle { c: centre, .. } => turn(centre),
            BoardShapeKind::Ellipse { c: centre, rx, ry, .. } => {
                turn(centre);
                if odd_quarter {
                    std::mem::swap(rx, ry);
                }
            }
            BoardShapeKind::EllArc {
                c: centre,
                rx,
                ry,
                start_deg,
                end_deg,
            } => {
                turn(centre);
                if odd_quarter {
                    std::mem::swap(rx, ry);
                }
                *start_deg = (*start_deg + deg).rem_euclid(360.0);
                *end_deg = (*end_deg + deg).rem_euclid(360.0);
            }
            BoardShapeKind::Rect { min, max, .. } | BoardShapeKind::RoundRect { min, max, .. } => {
                let (a, b) = (rotate_pt(*min, c, deg), rotate_pt(*max, c, deg));
                *min = [Nm(a[0].0.min(b[0].0)), Nm(a[1].0.min(b[1].0))];
                *max = [Nm(a[0].0.max(b[0].0)), Nm(a[1].0.max(b[1].0))];
            }
            BoardShapeKind::Image { min, max, rot, .. } => {
                let (a, b) = (rotate_pt(*min, c, deg), rotate_pt(*max, c, deg));
                *min = [Nm(a[0].0.min(b[0].0)), Nm(a[1].0.min(b[1].0))];
                *max = [Nm(a[0].0.max(b[0].0)), Nm(a[1].0.max(b[1].0))];
                // Board angles turn counter-clockwise on screen; `rot` counts clockwise quarter turns.
                if (quarter - quarter.round()).abs() < 1e-4 {
                    *rot = (*rot as i64 - quarter.round() as i64).rem_euclid(4) as u8;
                }
            }
            BoardShapeKind::Polygon { points, .. } | BoardShapeKind::Bezier { points } => points.iter_mut().for_each(turn),
        }
    }

    /// The point that grabs the shape when it is dragged: its centre, its first corner or first point.
    pub fn anchor(&self) -> Pt {
        match self {
            BoardShapeKind::Circle { c, .. } | BoardShapeKind::Ellipse { c, .. } | BoardShapeKind::EllArc { c, .. } => *c,
            BoardShapeKind::Rect { min, .. } | BoardShapeKind::RoundRect { min, .. } | BoardShapeKind::Image { min, .. } => *min,
            BoardShapeKind::Polygon { points, .. } | BoardShapeKind::Bezier { points } => points.first().copied().unwrap_or([Nm::ZERO; 2]),
        }
    }
}

/// Start and end angle of an arc sweeping counter-clockwise from `start` to `end` (end is taken after start;
/// equal angles give a full turn).
fn sweep(start: f64, end: f64) -> (f64, f64) {
    let end = if end <= start { end + 360.0 } else { end };
    (start, end)
}

/// Points of an arc of an ellipse of centre `c` (mm) and radii, from angle `a0` to `a1` (degrees). A full turn
/// gives `CIRCLE_STEPS` points without a repeated closing point.
fn ellipse_pts(c: [f64; 2], rx: f64, ry: f64, a0: f64, a1: f64) -> Vec<[f64; 2]> {
    let full = (a1 - a0 - 360.0).abs() < 1e-9;
    let steps = if full { CIRCLE_STEPS } else { (((a1 - a0) / 5.0).ceil() as usize).max(4) };
    let n = if full { steps } else { steps + 1 };
    (0..n)
        .map(|k| {
            let t = (a0 + (a1 - a0) * k as f64 / steps as f64).to_radians();
            [c[0] + rx * t.cos(), c[1] + ry * t.sin()]
        })
        .collect()
}

/// A point of the cubic Bezier curve of four control points `p` at parameter `t`.
fn cubic_at(p: &[[f64; 2]], t: f64) -> [f64; 2] {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    [0, 1].map(|i| a * p[0][i] + b * p[1][i] + c * p[2][i] + d * p[3][i])
}

/// `p` turned by `deg` about `c` (the sign of `selection::turn_pt`: positive turns counter-clockwise on screen).
pub fn rotate_pt(p: Pt, c: Pt, deg: f32) -> Pt {
    let t = (deg as f64).to_radians();
    let (dx, dy) = ((p[0].0 - c[0].0) as f64, (p[1].0 - c[1].0) as f64);
    let (s, k) = (t.sin(), t.cos());
    [Nm(c[0].0 + (dx * k - dy * s).round() as i64), Nm(c[1].0 + (dx * s + dy * k).round() as i64)]
}
