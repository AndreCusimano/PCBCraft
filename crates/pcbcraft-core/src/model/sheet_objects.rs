//! Schematic objects beyond parts, wires and net labels: connectivity objects (junctions, ports,
//! off-sheet connectors, buses, sheet symbols, No-ERC markers) and drawing objects (text, notes,
//! graphics). Behaviour lives in `sheet/` and `netlist/`.
//! Coordinates are sheet units (1 unit = 10 mil), like the rest of the schematic.

use serde::{Deserialize, Serialize};

/// Junction dot. Wires that cross without a junction are NOT connected; wires that meet at a wire
/// end (T or end-to-end) are connected with or without one. `auto` dots are placed by the editor
/// where a wire end makes a T or three or more ends meet (`sheet::connect::refresh_auto_junctions`)
/// and removed again when that stops being true; dots the person placed have `auto` false.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Junction {
    pub pos: [f32; 2],
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "crate::model::JunctionSize::is_medium")]
    pub size: crate::model::JunctionSize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
}

impl Junction {
    /// A dot the person placed.
    pub fn at(pos: [f32; 2]) -> Self {
        Junction {
            color: None,
            locked: false,
            size: Default::default(),
            pos,
            auto: false,
        }
    }
}

/// No-ERC marker: ERC reports nothing for a pin or wire end at this point.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoErc {
    pub pos: [f32; 2],
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
    /// Ids of the ERC checks (`netlist::erc::ERROR_CHECKS`) this marker suppresses; empty = all of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suppress: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
}

/// Parameter Set directive (format 26): a flag on a stem that sits on a wire. The net under the stem point
/// (found by connectivity, see `netlist::extract`) gets the net class `class` when the board is updated.
/// Attachment is geometric: moving the flag onto another wire attaches it to that net.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamSet {
    /// The stem point, on the wire.
    pub pos: [f32; 2],
    /// Quarter turns of the flag about the stem point.
    #[serde(default)]
    pub rot: u8,
    /// Name of the net class (a `Project::net_classes` entry; may be typed in before it exists).
    #[serde(default)]
    pub class: String,
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
}

/// Differential pair directive (format 26): one per wire, placed on each side of a pair. The net under it is
/// paired with the net of a matching name (`netlist::pairs::pair_nets`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiffPairMark {
    /// The stem point, on the wire.
    pub pos: [f32; 2],
    /// Quarter turns of the mark about the stem point.
    #[serde(default)]
    pub rot: u8,
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PortIo {
    #[default]
    Unspecified,
    Input,
    Output,
    Bidirectional,
}

/// Port: connects a net to other sheets. In a flat design ports with the same name connect across
/// sheets; in a hierarchical design a port connects to the matching `SheetEntry` of the parent's
/// sheet symbol. The connection point is `pos`; the shape extends `width` to the right (rot 0).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Port {
    pub pos: [f32; 2],
    pub name: String,
    #[serde(default)]
    pub io: PortIo,
    #[serde(default)]
    pub rot: u8,
    #[serde(default = "default_port_width")]
    pub width: f32,
    /// Anchor, colour, size, font and style (format 17; None = as before). The anchor is the square of the
    /// body's 3 x 3 grid that sits on `pos` (the body turns with `rot`); the name stays centred in the body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<super::TextStyle>,
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
}

fn default_port_width() -> f32 {
    40.0
}

/// Off-sheet connector: joins nets with the same name across the sheets of one hierarchy level.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OffSheet {
    pub pos: [f32; 2],
    pub name: String,
    #[serde(default)]
    pub rot: u8,
    /// Anchor, colour, size, font and style (format 17; None = as before). The anchor is the square of the
    /// body's 3 x 3 grid that sits on `pos` (the body turns with `rot`); the name stays centred in the body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<super::TextStyle>,
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
}

/// Bus: a thick polyline. It carries the nets named by the bus labels placed on it (e.g. `D[0..7]`);
/// bus entries join single wires to it. A bus never connects to a wire directly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bus {
    pub points: Vec<[f32; 2]>,
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
    /// Line width (format 38; Small = as before).
    #[serde(default, skip_serializing_if = "crate::model::LineWidth::is_small")]
    pub width: crate::model::LineWidth,
    /// Own colour; None = the document's colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
}

/// Bus entry: a short 45° segment from a point on a bus (`a`) to a wire end (`b`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BusEntry {
    pub a: [f32; 2],
    pub b: [f32; 2],
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EntrySide {
    #[default]
    Left,
    Right,
    Top,
    Bottom,
}

/// Entry on a sheet symbol: connects a wire on the parent sheet to the port of the same name on
/// the child sheet. `offset` is measured along `side` from the symbol's top-left corner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetEntry {
    pub name: String,
    pub side: EntrySide,
    pub offset: f32,
    #[serde(default)]
    pub io: PortIo,
    /// Length of the flag from the edge into the symbol (sheet units). None = the length of its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub len: Option<f32>,
}

/// Colours of a sheet symbol: the box's fill and border, and the marks and names of its entries.
/// The defaults are green fill, red border and yellow entries (the flag fill); a file without them reads the defaults.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetColours {
    pub fill: [u8; 3],
    pub border: [u8; 3],
    pub entry: [u8; 3],
}

impl Default for SheetColours {
    fn default() -> Self {
        SheetColours {
            fill: [0xb8, 0xf0, 0xb8],
            border: [0x96, 0x10, 0x10],
            entry: [0xff, 0xf3, 0xa0],
        }
    }
}

/// Sheet symbol: a box on a parent sheet that stands for a child sheet document (`child`, the
/// document name in the same project, e.g. "Power.SchDoc"). `pos` is the top-left corner. The entries
/// mirror the ports of the child (`sheet_links::sync_entries`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetSymbol {
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub designator: String,
    pub child: String,
    #[serde(default)]
    pub entries: Vec<SheetEntry>,
    #[serde(default)]
    pub colours: SheetColours,
    /// The link to the document this block stands for (see `SheetLink`).
    #[serde(default)]
    pub link: SheetLink,
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
}

/// What a component sheet keeps about its link: the linked document by id (renames follow it), the creation
/// order that sets the letter of a repeated sheet, whether the document is missing, and the port names the entries
/// were last synchronized with (a port renamed in place keeps its entry).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SheetLink {
    /// Id of the linked document; 0 = not resolved yet (a file saved before the link was by id: resolved by name).
    #[serde(default, skip_serializing_if = "is_zero_doc")]
    pub doc: u64,
    /// Creation order over the project's component sheets (the letters of a repeated sheet follow it). 0 = unknown.
    #[serde(default, skip_serializing_if = "is_zero_u32_order")]
    pub order: u32,
    /// The linked document is gone: the block is drawn disabled and ignored by the netlist.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
    /// Port names of the linked document at the last synchronization, in port order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<String>,
}

fn is_zero_doc(v: &u64) -> bool {
    *v == 0
}

fn is_zero_u32_order(v: &u32) -> bool {
    *v == 0
}

impl SheetEntry {
    /// Connection point of the entry in sheet coordinates.
    pub fn point(&self, s: &SheetSymbol) -> [f32; 2] {
        let [x, y] = s.pos;
        let [w, h] = s.size;
        match self.side {
            EntrySide::Left => [x, y + self.offset],
            EntrySide::Right => [x + w, y + self.offset],
            EntrySide::Top => [x + self.offset, y],
            EntrySide::Bottom => [x + self.offset, y + h],
        }
    }
}

/// Free text on the sheet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SchText {
    pub pos: [f32; 2],
    pub text: String,
    #[serde(default = "default_text_size")]
    pub size: f32,
    #[serde(default)]
    pub rot: u8,
    /// Anchor, colour, font and style (format 17; None = as before).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<super::TextStyle>,
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
}

fn default_text_size() -> f32 {
    8.0
}

/// Note: a box with wrapped text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SchNote {
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub text: String,
    /// Anchor (where the text block sits in the box), colour, size, font and style (format 17; None = as before).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<super::TextStyle>,
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
    /// Shown as a small icon on the sheet instead of the whole note.
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub collapsed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<[u8; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<[u8; 3]>,
}

/// Drawing objects (no electrical meaning). The first five kinds take their line colour from the sheet. The
/// later kinds (format 24) carry a line `width` in sheet units and their own `color` (None = the sheet's colour).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SchDrawing {
    Line {
        points: Vec<[f32; 2]>,
        width: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<[u8; 3]>,
        #[serde(default, skip_serializing_if = "crate::model::DrawExt::is_default")]
        ext: crate::model::DrawExt,
    },
    Rect {
        min: [f32; 2],
        max: [f32; 2],
        filled: bool,
        #[serde(default = "one")]
        width: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<[u8; 3]>,
        #[serde(default, skip_serializing_if = "crate::model::DrawExt::is_default")]
        ext: crate::model::DrawExt,
    },
    Polygon {
        points: Vec<[f32; 2]>,
        filled: bool,
        #[serde(default = "one")]
        width: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<[u8; 3]>,
        #[serde(default, skip_serializing_if = "crate::model::DrawExt::is_default")]
        ext: crate::model::DrawExt,
    },
    Ellipse {
        c: [f32; 2],
        r: [f32; 2],
        filled: bool,
        #[serde(default = "one")]
        width: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<[u8; 3]>,
        #[serde(default, skip_serializing_if = "crate::model::DrawExt::is_default")]
        ext: crate::model::DrawExt,
    },
    Arc {
        c: [f32; 2],
        r: f32,
        start_deg: f32,
        end_deg: f32,
        #[serde(default = "one")]
        width: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<[u8; 3]>,
        #[serde(default, skip_serializing_if = "crate::model::DrawExt::is_default")]
        ext: crate::model::DrawExt,
    },
    /// Full circle: centre and radius.
    Circle {
        c: [f32; 2],
        r: f32,
        filled: bool,
        #[serde(default = "one")]
        width: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<[u8; 3]>,
        #[serde(default, skip_serializing_if = "crate::model::DrawExt::is_default")]
        ext: crate::model::DrawExt,
    },
    /// Elliptical arc: centre, radii and the parametric start and end angles (degrees), swept counter-clockwise
    /// as `Arc` is.
    EllArc {
        c: [f32; 2],
        r: [f32; 2],
        start_deg: f32,
        end_deg: f32,
        #[serde(default = "one")]
        width: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<[u8; 3]>,
        #[serde(default, skip_serializing_if = "crate::model::DrawExt::is_default")]
        ext: crate::model::DrawExt,
    },
    /// Rounded rectangle: the corners `min` and `max` of the box as it is shown, and the corner radii `rx`, `ry`.
    RoundRect {
        min: [f32; 2],
        max: [f32; 2],
        rx: f32,
        ry: f32,
        filled: bool,
        #[serde(default = "one")]
        width: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<[u8; 3]>,
        #[serde(default, skip_serializing_if = "crate::model::DrawExt::is_default")]
        ext: crate::model::DrawExt,
    },
    /// Cubic Bezier chain: 4 points for the first segment, then 3 more (two controls and the end) per segment,
    /// so the end point of one segment starts the next.
    Bezier {
        points: Vec<[f32; 2]>,
        #[serde(default = "one")]
        width: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<[u8; 3]>,
        #[serde(default, skip_serializing_if = "crate::model::DrawExt::is_default")]
        ext: crate::model::DrawExt,
    },
    /// A picture (PNG or JPEG) shown in the box `min`..`max`. `data` is the base64 of the file's bytes, `px` its
    /// size in pixels, `rot` the quarter turns of the picture inside the box, `keep_aspect` the box's shape rule.
    Image {
        min: [f32; 2],
        max: [f32; 2],
        #[serde(default)]
        rot: u8,
        #[serde(default = "yes")]
        keep_aspect: bool,
        #[serde(default)]
        px: [u32; 2],
        #[serde(default)]
        name: String,
        #[serde(default)]
        data: String,
        /// Whether a thin outline is drawn round the picture's box.
        #[serde(default)]
        border: bool,
        #[serde(default, skip_serializing_if = "crate::model::DrawExt::is_default")]
        ext: crate::model::DrawExt,
    },
}

fn one() -> f32 {
    1.0
}

fn yes() -> bool {
    true
}

/// Samples per curve segment (a Bezier segment, an elliptical arc).
pub const CURVE_STEPS: usize = 32;
const CORNER_STEPS: usize = 8;
const CIRCLE_STEPS: usize = 48;

/// Point at parameter `t` (0..1) of the cubic Bezier curve with control points `p`.
pub fn bezier_point(p: [[f32; 2]; 4], t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    [0, 1].map(|k| a * p[0][k] + b * p[1][k] + c * p[2][k] + d * p[3][k])
}

/// The number of points a Bezier chain keeps: 1 + 3 per complete segment (fewer than 4 points keep none).
pub fn bezier_len(n: usize) -> usize {
    if n < 4 {
        0
    } else {
        1 + 3 * ((n - 1) / 3)
    }
}

/// The sampled polyline of a Bezier chain. Both end points of every segment are exact; an incomplete trailing
/// segment is left out.
pub fn bezier_samples(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let segs = bezier_len(points.len()).saturating_sub(1) / 3;
    let mut out = vec![];
    for seg in 0..segs {
        let p = [points[3 * seg], points[3 * seg + 1], points[3 * seg + 2], points[3 * seg + 3]];
        let from = if seg == 0 { 0 } else { 1 };
        out.extend((from..=CURVE_STEPS).map(|k| bezier_point(p, k as f32 / CURVE_STEPS as f32)));
    }
    out
}

/// The sampled points of an elliptical arc (both end angles included).
pub fn ell_arc_points(c: [f32; 2], r: [f32; 2], start_deg: f32, end_deg: f32) -> Vec<[f32; 2]> {
    (0..=CURVE_STEPS)
        .map(|i| {
            let a = (start_deg + (end_deg - start_deg) * i as f32 / CURVE_STEPS as f32).to_radians();
            [c[0] + r[0] * a.cos(), c[1] + r[1] * a.sin()]
        })
        .collect()
}

/// The closed outline of a rounded rectangle: four corner arcs, each joined to the next. The radii are limited
/// to half the box.
pub fn round_rect_points(min: [f32; 2], max: [f32; 2], rx: f32, ry: f32) -> Vec<[f32; 2]> {
    let rx = rx.clamp(0.0, ((max[0] - min[0]) / 2.0).max(0.0));
    let ry = ry.clamp(0.0, ((max[1] - min[1]) / 2.0).max(0.0));
    // Each corner: its arc centre and the angle the arc starts at (the arc runs a quarter turn on from there).
    let pi = std::f32::consts::PI;
    let corners = [
        ([min[0] + rx, min[1] + ry], pi),
        ([max[0] - rx, min[1] + ry], 1.5 * pi),
        ([max[0] - rx, max[1] - ry], 0.0),
        ([min[0] + rx, max[1] - ry], 0.5 * pi),
    ];
    let mut out = vec![];
    for (c, a0) in corners {
        // The straight sides join the arcs' ends, so every arc is taken whole.
        out.extend((0..=CORNER_STEPS).map(|i| {
            let a = a0 + std::f32::consts::FRAC_PI_2 * i as f32 / CORNER_STEPS as f32;
            [c[0] + rx * a.cos(), c[1] + ry * a.sin()]
        }));
    }
    out
}

/// Swaps the width and height of the box `min`..`max` about its centre.
fn turn_box(min: &mut [f32; 2], max: &mut [f32; 2]) {
    let c = [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0];
    let (hw, hh) = ((max[0] - min[0]) / 2.0, (max[1] - min[1]) / 2.0);
    *min = [c[0] - hh, c[1] - hw];
    *max = [c[0] + hh, c[1] + hw];
}

impl SchDrawing {
    /// Outline points of the kinds added in format 24 (`None` for the earlier kinds, which `sheet::obj_graphic`
    /// samples). A closed outline has no repeated first point; a picture gives its four corners.
    pub fn new_kind_points(&self) -> Option<Vec<[f32; 2]>> {
        Some(match self {
            SchDrawing::Circle { c, r, .. } => (0..CIRCLE_STEPS)
                .map(|i| {
                    let a = std::f32::consts::TAU * i as f32 / CIRCLE_STEPS as f32;
                    [c[0] + r * a.cos(), c[1] + r * a.sin()]
                })
                .collect(),
            SchDrawing::EllArc { c, r, start_deg, end_deg, .. } => ell_arc_points(*c, *r, *start_deg, *end_deg),
            SchDrawing::RoundRect { min, max, rx, ry, .. } => round_rect_points(*min, *max, *rx, *ry),
            SchDrawing::Bezier { points, .. } => bezier_samples(points),
            SchDrawing::Image { min, max, .. } => vec![*min, [max[0], min[1]], *max, [min[0], max[1]]],
            _ => return None,
        })
    }

    /// Turns a box-shaped drawing a quarter turn about its centre: the width and
    /// height swap, the radii swap, and a picture turns with it. False for the other kinds.
    pub fn turn(&mut self) -> bool {
        match self {
            SchDrawing::RoundRect { min, max, rx, ry, .. } => {
                turn_box(min, max);
                std::mem::swap(rx, ry);
            }
            SchDrawing::Image { min, max, rot, .. } => {
                turn_box(min, max);
                // One counter-clockwise quarter turn (stored turns count clockwise, as `sheet::geom::rot_v`).
                *rot = (*rot + 3) % 4;
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
    }

    #[test]
    fn bezier_passes_through_its_end_points_and_the_midpoint() {
        let p = [[0.0, 0.0], [10.0, 30.0], [20.0, 30.0], [30.0, 0.0]];
        let s = bezier_samples(&p);
        assert_eq!(s.len(), CURVE_STEPS + 1);
        assert_eq!(s[0], [0.0, 0.0]);
        assert_eq!(*s.last().unwrap(), [30.0, 0.0]);
        // At t = 0.5 the cubic sits at (15, 22.5).
        assert!(near(bezier_point(p, 0.5), [15.0, 22.5]));
        assert!(near(s[CURVE_STEPS / 2], [15.0, 22.5]));
    }

    #[test]
    fn bezier_chain_shares_end_points_and_drops_an_incomplete_tail() {
        assert_eq!(bezier_len(3), 0);
        assert_eq!(bezier_len(4), 4);
        assert_eq!(bezier_len(6), 4, "two extra points are not a segment");
        assert_eq!(bezier_len(7), 7);
        let chain = [[0.0, 0.0], [0.0, 10.0], [10.0, 10.0], [10.0, 0.0], [20.0, 0.0], [20.0, 10.0], [30.0, 10.0]];
        let s = bezier_samples(&chain);
        assert_eq!(s.len(), 2 * CURVE_STEPS + 1);
        assert!(near(s[CURVE_STEPS], [10.0, 0.0]), "the shared end point joins the segments");
        assert!(near(*s.last().unwrap(), [30.0, 10.0]));
        // Only the complete first segment is sampled when the chain stops at a control point.
        assert_eq!(bezier_samples(&chain[..6]).len(), CURVE_STEPS + 1);
        assert!(bezier_samples(&chain[..3]).is_empty());
    }

    #[test]
    fn elliptical_arc_runs_from_its_start_to_its_end_angle() {
        let p = ell_arc_points([10.0, 20.0], [30.0, 10.0], 0.0, 90.0);
        assert!(near(p[0], [40.0, 20.0]));
        assert!(near(*p.last().unwrap(), [10.0, 30.0]));
        assert!(p.iter().all(|q| {
            let (x, y) = ((q[0] - 10.0) / 30.0, (q[1] - 20.0) / 10.0);
            (x * x + y * y - 1.0).abs() < 1e-4
        }));
    }

    #[test]
    fn round_rectangle_outline_has_its_corners_cut() {
        let pts = round_rect_points([0.0, 0.0], [100.0, 50.0], 10.0, 10.0);
        // The straight sides meet the corner arcs at these points.
        assert!(pts.iter().any(|q| near(*q, [10.0, 0.0])));
        assert!(pts.iter().any(|q| near(*q, [100.0, 10.0])));
        assert!(pts.iter().any(|q| near(*q, [10.0, 50.0])));
        // The sharp corner is not in the outline: the nearest sample to (0, 0) is well away from it.
        let nearest = pts.iter().map(|q| (q[0] * q[0] + q[1] * q[1]).sqrt()).fold(f32::MAX, f32::min);
        assert!(nearest > 3.0, "{nearest}");
        assert!(pts.iter().all(|q| (0.0..=100.0).contains(&q[0]) && (0.0..=50.0).contains(&q[1])));
        // Radii larger than the box are limited to half of it.
        let big = round_rect_points([0.0, 0.0], [20.0, 20.0], 99.0, 99.0);
        assert!(big.iter().all(|q| (0.0..=20.0).contains(&q[0]) && (0.0..=20.0).contains(&q[1])));
    }

    #[test]
    fn a_quarter_turn_swaps_the_box_and_the_radii() {
        let mut d = SchDrawing::RoundRect {
            ext: Default::default(),
            min: [0.0, 0.0],
            max: [100.0, 50.0],
            rx: 10.0,
            ry: 5.0,
            filled: false,
            width: 1.0,
            color: None,
        };
        assert!(d.turn());
        let SchDrawing::RoundRect { min, max, rx, ry, .. } = &d else { unreachable!() };
        assert_eq!((*min, *max), ([25.0, -25.0], [75.0, 75.0]));
        assert_eq!((*rx, *ry), (5.0, 10.0));
        // A picture turns its box about the centre (20, 10) and its quarter count goes on (3 + 3 = 2).
        let mut pic = SchDrawing::Image {
            ext: Default::default(),
            min: [0.0, 0.0],
            max: [40.0, 20.0],
            rot: 3,
            keep_aspect: true,
            px: [4, 2],
            name: String::new(),
            data: String::new(),
            border: false,
        };
        assert!(pic.turn());
        let SchDrawing::Image { rot, min, max, .. } = &pic else { unreachable!() };
        assert_eq!(*rot, 2);
        assert_eq!((*min, *max), ([10.0, -10.0], [30.0, 30.0]));
        let mut rect = SchDrawing::Rect {
            color: None,
            ext: Default::default(),
            width: 1.0,
            min: [0.0, 0.0],
            max: [1.0, 1.0],
            filled: false,
        };
        assert!(!rect.turn(), "the other kinds do not turn");
    }

    #[test]
    fn every_new_kind_survives_a_save_and_load() {
        let kinds = vec![
            SchDrawing::Circle {
                ext: Default::default(),
                c: [1.0, 2.0],
                r: 3.0,
                filled: true,
                width: 2.0,
                color: Some([10, 20, 30]),
            },
            SchDrawing::EllArc {
                ext: Default::default(),
                c: [1.0, 2.0],
                r: [3.0, 4.0],
                start_deg: 10.0,
                end_deg: 200.0,
                width: 1.5,
                color: None,
            },
            SchDrawing::RoundRect {
                ext: Default::default(),
                min: [0.0, 0.0],
                max: [9.0, 7.0],
                rx: 2.0,
                ry: 1.0,
                filled: false,
                width: 1.0,
                color: Some([0, 0, 0]),
            },
            SchDrawing::Bezier {
                ext: Default::default(),
                points: vec![[0.0, 0.0], [1.0, 2.0], [3.0, 2.0], [4.0, 0.0]],
                width: 1.0,
                color: None,
            },
            SchDrawing::Image {
                ext: Default::default(),
                min: [0.0, 0.0],
                max: [48.0, 24.0],
                rot: 2,
                keep_aspect: false,
                px: [96, 48],
                name: "logo.png".into(),
                data: "AAEC".into(),
                border: false,
            },
        ];
        for d in kinds {
            let json = serde_json::to_string(&d).unwrap();
            let back: SchDrawing = serde_json::from_str(&json).unwrap();
            assert_eq!(back, d, "{json}");
        }
    }

    #[test]
    fn new_kinds_read_with_their_defaults_when_fields_are_missing() {
        let c: SchDrawing = serde_json::from_str(r#"{"Circle":{"c":[0.0,0.0],"r":5.0,"filled":false}}"#).unwrap();
        assert_eq!(
            c,
            SchDrawing::Circle {
                ext: Default::default(),
                c: [0.0, 0.0],
                r: 5.0,
                filled: false,
                width: 1.0,
                color: None
            }
        );
        let b: SchDrawing = serde_json::from_str(r#"{"Bezier":{"points":[[0.0,0.0],[1.0,1.0],[2.0,1.0],[3.0,0.0]]}}"#).unwrap();
        assert!(matches!(b, SchDrawing::Bezier { width, color: None, .. } if width == 1.0));
        let i: SchDrawing = serde_json::from_str(r#"{"Image":{"min":[0.0,0.0],"max":[4.0,2.0]}}"#).unwrap();
        assert!(matches!(i, SchDrawing::Image { keep_aspect: true, rot: 0, .. }));
    }
}
