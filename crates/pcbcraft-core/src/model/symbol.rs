//! Schematic symbols as data. A `SymbolDef` holds the pins and the drawing of one symbol in
//! sheet units (1 unit = 10 mil). Sheets keep a copy of the definitions their parts use; the
//! built-in set (`builtin_symbols`) reproduces the symbols of the first versions.

use super::{Sheet, TbAlign, TbVAlign, TextStyle, SUB_PER_U};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// Whether an element of part `own` (0 = common to all parts) is shown for part `part` (0 = the whole symbol).
pub fn part_shown(own: u8, part: u8) -> bool {
    own == 0 || part == 0 || own == part
}

/// The letter of a symbol part: 1 = "A", 2 = "B", ... 26 = "Z"; past Z the number. 0 (no part) is "".
pub fn part_letter(part: u8) -> String {
    match part {
        0 => String::new(),
        1..=26 => char::from(b'A' + part - 1).to_string(),
        n => n.to_string(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PinType {
    Input,
    Output,
    Bidirectional,
    Passive,
    Power,
    OpenCollector,
    OpenEmitter,
    HiZ,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinDef {
    pub number: String,
    pub name: String,
    pub ptype: PinType,
    /// Connection point (the pin tip), local coordinates.
    pub pos: [f32; 2],
    /// Drawn length from the tip towards the body.
    pub len: f32,
    /// Direction from the tip to the body: 0 = +x, 1 = +y, 2 = -x, 3 = -y.
    pub dir: u8,
    pub show_number: bool,
    pub show_name: bool,
    /// 0 = all parts of a multi-part symbol, 1.. = that part only (a pin written before parts read as 0).
    #[serde(default)]
    pub part: u8,
}

impl PinDef {
    /// Whether the pin is drawn and connects for part `part` (see `part_shown`).
    pub fn shown_in(&self, part: u8) -> bool {
        part_shown(self.part, part)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SymStroke {
    /// Width 1.0 (the line width of the zoom level).
    Line,
    /// Width 1.4.
    Thick14,
    /// Width 1.6.
    Thick16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    CenterBottom,
    CenterCenter,
    LeftCenter,
}

/// How a closed shape is filled: nothing, the body colour, or the border colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FillMode {
    #[default]
    None,
    Body,
    Border,
}

/// The look of a graphic beyond its kind: width, fill and colours. Every field is optional and left out of the
/// file when unset, so the schematic's own widths and colours apply and older files read the same.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SymStyle {
    /// Outline width in U (None: the width of the stroke kind).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// The fill (None: from the older `filled` flag, true = body).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<FillMode>,
    /// Colour of the body fill (None: the schematic's body fill).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_color: Option<[u8; 4]>,
    /// Colour of the outline, and of a border fill (None: the schematic's body line).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_color: Option<[u8; 4]>,
    /// The part of a multi-part symbol this graphic belongs to (0 = common to all parts). Kept in the style so
    /// every shape keeps its literal form; a text has no style and is common to all parts.
    #[serde(default, skip_serializing_if = "is_common_part")]
    pub part: u8,
}

fn is_common_part(part: &u8) -> bool {
    *part == 0
}

/// Serde skip for a quarter-turn count left at zero.
pub fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

impl SymStyle {
    /// The fill of a shape whose older `filled` flag is `filled`.
    pub fn fill_mode(&self, filled: bool) -> FillMode {
        self.fill.unwrap_or(if filled { FillMode::Body } else { FillMode::None })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SymGraphic {
    Line {
        a: [f32; 2],
        b: [f32; 2],
        stroke: SymStroke,
        #[serde(flatten)]
        style: SymStyle,
    },
    Polyline {
        pts: Vec<[f32; 2]>,
        stroke: SymStroke,
        #[serde(flatten)]
        style: SymStyle,
    },
    Polygon {
        pts: Vec<[f32; 2]>,
        filled: bool,
        #[serde(flatten)]
        style: SymStyle,
    },
    /// A rectangle; `r` is the corner radius in sub-units (0 = square corners; older files have none).
    Rect {
        min: [f32; 2],
        max: [f32; 2],
        filled: bool,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        r: f32,
        #[serde(flatten)]
        style: SymStyle,
    },
    Circle {
        c: [f32; 2],
        r: f32,
        filled: bool,
        #[serde(flatten)]
        style: SymStyle,
    },
    Arc {
        c: [f32; 2],
        r: f32,
        start_deg: f32,
        end_deg: f32,
        #[serde(flatten)]
        style: SymStyle,
    },
    /// An ellipse: its centre and its radii along x and y (sub-units).
    Ellipse {
        c: [f32; 2],
        r: [f32; 2],
        filled: bool,
        #[serde(flatten)]
        style: SymStyle,
    },
    /// An elliptical arc: centre, radii and the parametric start and end angles (degrees), as the schematic's
    /// `SchDrawing::EllArc`.
    EllArc {
        c: [f32; 2],
        r: [f32; 2],
        start_deg: f32,
        end_deg: f32,
        #[serde(flatten)]
        style: SymStyle,
    },
    /// A cubic Bezier chain, as the schematic's `SchDrawing::Bezier`: 4 points for the first segment, then 3 more
    /// (two controls and the end) per segment.
    Bezier {
        pts: Vec<[f32; 2]>,
        #[serde(flatten)]
        style: SymStyle,
    },
    /// The text "{value}" is replaced by the part value. `align` is the legacy anchor, used when there is no `style`;
    /// a styled text is anchored by the style's 3 x 3 anchor, and `align` is kept to match it.
    Text {
        pos: [f32; 2],
        text: String,
        size: f32,
        align: TextAlign,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<TextStyle>,
        /// The part this text belongs to (0 = common to all parts). Older files have no part: common.
        #[serde(default, skip_serializing_if = "is_common_part")]
        part: u8,
        /// Quarter turns of the text, counter-clockwise, about its anchor (`pos`). Older files: upright.
        #[serde(default, skip_serializing_if = "is_zero_u8")]
        rot: u8,
        /// "Keep upright at its point": the centre of the text's box (as drawn at rotation 0) is a fixed point of the
        /// symbol. It turns and mirrors with the symbol about the symbol's origin, and the text is drawn centred on it,
        /// always upright (`sheet::part_text::upright_point`). Older files: false, the text is anchored at `pos`.
        #[serde(default, skip_serializing_if = "is_false")]
        upright: bool,
    },
}

/// Serde skip for a length left at zero.
pub fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

impl SymGraphic {
    /// The part this graphic belongs to (0 = common to all parts).
    pub fn part(&self) -> u8 {
        match self {
            SymGraphic::Text { part, .. } => *part,
            g => g.style().map_or(0, |s| s.part),
        }
    }

    /// The style of a shape (None for a text, which has none).
    pub fn style(&self) -> Option<&SymStyle> {
        match self {
            SymGraphic::Line { style, .. }
            | SymGraphic::Polyline { style, .. }
            | SymGraphic::Polygon { style, .. }
            | SymGraphic::Rect { style, .. }
            | SymGraphic::Circle { style, .. }
            | SymGraphic::Arc { style, .. }
            | SymGraphic::Ellipse { style, .. }
            | SymGraphic::EllArc { style, .. }
            | SymGraphic::Bezier { style, .. } => Some(style),
            SymGraphic::Text { .. } => None,
        }
    }

    /// The style of a shape, mutable (None for a text).
    pub fn style_mut(&mut self) -> Option<&mut SymStyle> {
        match self {
            SymGraphic::Line { style, .. }
            | SymGraphic::Polyline { style, .. }
            | SymGraphic::Polygon { style, .. }
            | SymGraphic::Rect { style, .. }
            | SymGraphic::Circle { style, .. }
            | SymGraphic::Arc { style, .. }
            | SymGraphic::Ellipse { style, .. }
            | SymGraphic::EllArc { style, .. }
            | SymGraphic::Bezier { style, .. } => Some(style),
            SymGraphic::Text { .. } => None,
        }
    }

    /// The sampled outline (sub-units) of the shapes drawn as curves, with the schematic's geometry
    /// (`sheet_objects`): an ellipse, an elliptical arc, a Bezier chain and a rectangle with round corners; and
    /// whether it closes (a closed outline has no repeated first point). None for the other shapes, which the
    /// drawing code draws as they are.
    pub fn curve_outline(&self) -> Option<(Vec<[f32; 2]>, bool)> {
        use super::sheet_objects::{bezier_samples, ell_arc_points, round_rect_points};
        Some(match self {
            SymGraphic::Rect { min, max, r, .. } if *r > 0.0 => (round_rect_points(*min, *max, *r, *r), true),
            SymGraphic::Ellipse { c, r, .. } => {
                let mut pts = ell_arc_points(*c, *r, 0.0, 360.0);
                pts.pop();
                (pts, true)
            }
            SymGraphic::EllArc { c, r, start_deg, end_deg, .. } => (ell_arc_points(*c, *r, *start_deg, *end_deg), false),
            SymGraphic::Bezier { pts, .. } => (bezier_samples(pts), false),
            _ => return None,
        })
    }

    /// Whether the graphic is drawn for part `part` (see `part_shown`).
    pub fn shown_in(&self, part: u8) -> bool {
        part_shown(self.part(), part)
    }
}

/// Size of a pin's number and of its name, in sub-units (0.6 U).
pub const PIN_TEXT_SIZE: f32 = 6.0;
/// Gap between the body end of a pin and its name, in sub-units.
const PIN_NAME_GAP: f32 = 2.0;

/// Where a text of a symbol goes, on the symbol's own frame (the origin of the symbol, turned with the symbol):
/// the anchor point (sub-units), the anchor's place in the text's box, and whether the text reads up (turned a
/// quarter counter-clockwise on the page). The same place is used by the drawing, the plot and the hit tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextPlace {
    pub at: [f32; 2],
    pub align: TbAlign,
    pub valign: TbVAlign,
    pub turned: bool,
}

/// Turns a vector by `r` quarter turns, with the sense of `sheet::geom::rot_v`.
pub fn turn_vec(v: [f32; 2], r: u8) -> [f32; 2] {
    match r % 4 {
        0 => v,
        1 => [-v[1], v[0]],
        2 => [-v[0], -v[1]],
        _ => [v[1], -v[0]],
    }
}

/// The stored rotation after one Space press: a quarter turn counter-clockwise on the screen. Stored
/// rotations count clockwise steps (`turn_vec`, `sheet::geom::rot_v`), so one counter-clockwise step is
/// `r - 1` (mod 4): a pin pointing right (+x) points up after one press.
pub fn turn_ccw_rot(r: u8) -> u8 {
    (r + 3) % 4
}

/// The unit vector of a pin direction (0 = +x, 1 = +y, 2 = -x, 3 = -y).
pub fn pin_dir_vec(dir: u8) -> [f32; 2] {
    [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]][(dir % 4) as usize]
}

/// The pin's tip, the end of its drawn line and the unit vector from tip to body, on the page (turned by `rot`).
fn pin_on_page(p: &PinDef, rot: u8) -> ([f32; 2], [f32; 2], [f32; 2]) {
    let tip = turn_vec(p.pos, rot);
    let d = turn_vec(pin_dir_vec(p.dir), rot);
    (tip, [tip[0] + d[0] * p.len, tip[1] + d[1] * p.len], d)
}

/// The angle (radians) a pin's texts are drawn at, for the pin direction `dir` on the symbol turned by `rot`: a
/// quarter counter-clockwise on a vertical pin (its line is up or down, -90 degrees), level otherwise.
pub fn pin_text_angle(dir: u8, rot: u8) -> f32 {
    if (dir + rot) % 2 == 1 {
        -std::f32::consts::FRAC_PI_2
    } else {
        0.0
    }
}

/// Where the number of a pin goes, for the symbol turned by `rot`. A pin on the page's horizontal is numbered above
/// its line, level; a vertical one is numbered to the left of its line, turned a quarter counter-clockwise (readable
/// from the right side of the page).
pub fn pin_number_place(p: &PinDef, rot: u8) -> TextPlace {
    let (tip, body, _) = pin_on_page(p, rot);
    let mid = [(tip[0] + body[0]) / 2.0, (tip[1] + body[1]) / 2.0];
    let turned = pin_text_angle(p.dir, rot) != 0.0;
    let at = if turned { [mid[0] - 1.0, mid[1]] } else { [mid[0], mid[1] - 1.0] };
    TextPlace {
        at,
        align: TbAlign::Center,
        valign: TbVAlign::Bottom,
        turned,
    }
}

/// Where the name of a pin goes: just inside the body, on the pin's line. A horizontal pin's name reads level; a
/// vertical pin's name is turned like its number and runs into the body.
pub fn pin_name_place(p: &PinDef, rot: u8) -> TextPlace {
    let (_, body, d) = pin_on_page(p, rot);
    let at = [body[0] + d[0] * PIN_NAME_GAP, body[1] + d[1] * PIN_NAME_GAP];
    let (align, turned) = match (p.dir + rot) % 4 {
        0 => (TbAlign::Left, false),
        1 => (TbAlign::Right, true),
        2 => (TbAlign::Right, false),
        _ => (TbAlign::Left, true),
    };
    TextPlace {
        at,
        align,
        valign: TbVAlign::Middle,
        turned,
    }
}

/// The four corners of a text's box (sub-units, on the page): the anchor square of the box is `at`, the box hangs
/// around it as the anchor says, and `turned` turns it a quarter counter-clockwise about `at`. `size` is the
/// measured width and height of the text.
pub fn text_box(at: [f32; 2], size: [f32; 2], align: TbAlign, valign: TbVAlign, turned: bool) -> [[f32; 2]; 4] {
    let (w, h) = (size[0], size[1]);
    let a = [
        match align {
            TbAlign::Left => 0.0,
            TbAlign::Center => w / 2.0,
            TbAlign::Right => w,
        },
        match valign {
            TbVAlign::Top => 0.0,
            TbVAlign::Middle => h / 2.0,
            TbVAlign::Bottom => h,
        },
    ];
    [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]].map(|c| {
        let v = [c[0] - a[0], c[1] - a[1]];
        let v = if turned { [v[1], -v[0]] } else { v };
        [at[0] + v[0], at[1] + v[1]]
    })
}

/// `text_box` for a text turned `rot` quarter turns (counter-clockwise, as `sheet::geom::rot_v`) about its anchor.
pub fn text_box_turned(at: [f32; 2], size: [f32; 2], align: TbAlign, valign: TbVAlign, rot: u8) -> [[f32; 2]; 4] {
    let mut out = text_box(at, size, align, valign, false);
    for p in out.iter_mut() {
        let (dx, dy) = (p[0] - at[0], p[1] - at[1]);
        let (rx, ry) = match rot % 4 {
            0 => (dx, dy),
            1 => (-dy, dx),
            2 => (-dx, -dy),
            _ => (dy, -dx),
        };
        *p = [at[0] + rx, at[1] + ry];
    }
    out
}

/// The anchor of a graphic's text: its style's 3 x 3 anchor, or the legacy alignment when it has no style.
pub fn text_anchor(align: TextAlign, style: Option<&TextStyle>) -> (TbAlign, TbVAlign) {
    match style {
        Some(s) => (s.align, s.valign),
        None => match align {
            TextAlign::CenterBottom => (TbAlign::Center, TbVAlign::Bottom),
            TextAlign::CenterCenter => (TbAlign::Center, TbVAlign::Middle),
            TextAlign::LeftCenter => (TbAlign::Left, TbVAlign::Middle),
        },
    }
}

/// The nearest legacy alignment of a 3 x 3 anchor (kept in `Text::align` when a style is set).
pub fn legacy_align(h: TbAlign, v: TbVAlign) -> TextAlign {
    if h == TbAlign::Left {
        TextAlign::LeftCenter
    } else if v == TbVAlign::Bottom {
        TextAlign::CenterBottom
    } else {
        TextAlign::CenterCenter
    }
}

/// Power objects: they carry a net name instead of a designator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PowerStyle {
    Ground,
    Power,
    Port,
}

/// The hand-drawn single drawing of format 21 and earlier (`SymbolDefFile::single`): its pins, graphics and box.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SymbolBody {
    #[serde(default)]
    pub pins: Vec<PinDef>,
    #[serde(default)]
    pub graphics: Vec<SymGraphic>,
    #[serde(default)]
    pub bbox: [[f32; 2]; 2],
}

/// One alternative of a symbol beyond the first (see `SymbolDef::alternates`): its own parts, with the same fields
/// as the parts of the symbol itself. Every alternative of a symbol has the same pins.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SymbolAlt {
    pub name: String,
    pub parts: u8,
    pub pins: Vec<PinDef>,
    pub graphics: Vec<SymGraphic>,
    pub bbox: [[f32; 2]; 2],
    pub part_offsets: Vec<[f32; 2]>,
}

/// A schematic symbol. Its own pins, graphics, parts and part offsets are alternative 0; `alternates` holds the
/// others, so alternative `i` is `alternates[i - 1]` (see `alt_def`). A one-part alternative is an alternative like
/// the others. Format 22 and earlier had one hand-drawn single drawing, which reads as the alternative "Single".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "SymbolDefFile")]
pub struct SymbolDef {
    pub name: String,
    pub description: String,
    pub prefix: String,
    pub default_value: String,
    pub power: Option<PowerStyle>,
    pub parts: u8,
    pub bbox: [[f32; 2]; 2],
    pub pins: Vec<PinDef>,
    pub graphics: Vec<SymGraphic>,
    /// Where part k sits (index k-1), in sub-units: its objects are moved by this offset in the single-part view
    /// and on the All canvas. A missing entry is the automatic layout (see `part_offsets_resolved`). Older files
    /// have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub part_offsets: Vec<[f32; 2]>,
    /// The name of alternative 0 (empty: "Alternative 1", see `alt_name`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub alt0_name: String,
    /// The alternatives after alternative 0. Empty for a symbol with one alternative (every older file).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternates: Vec<SymbolAlt>,
    /// Power ports: the colour of the drawing's lines and pin on the sheet (None: the schematic power colour). The
    /// shapes keep their own outline colour when they have one. Older files have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_color: Option<[u8; 4]>,
    /// Power ports: the net name is not drawn by a port placed from this symbol (the placed part takes
    /// `hide_net_name`). Older files show it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub show_name_off: bool,
    /// Power ports and directives: the look of the symbol's tool-bar icon (`sheet::sym_icon`). Older files: the
    /// drawing without its texts, in the tool-bar red.
    #[serde(default, skip_serializing_if = "IconLook::is_default")]
    pub icon: IconLook,
}

/// The look of the tool-bar icon of a drawn symbol (a power port or a directive): whether it shows the symbol's texts,
/// and its colour. Both are left out of the file at their defaults.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconLook {
    /// The icon shows the symbol's texts (`{value}` as the default net name). Off: the shapes and pins only.
    #[serde(default, skip_serializing_if = "is_false")]
    pub texts: bool,
    /// The colour of the whole icon (None: the tool-bar red).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 4]>,
}

impl IconLook {
    pub fn is_default(&self) -> bool {
        *self == IconLook::default()
    }
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// The symbol as it is read from a file. Format 22 and earlier wrote one single drawing (`single`); it becomes the
/// first alternative after alternative 0, named "Single" with one part. Saving never writes `single`, so the
/// conversion happens once, on the way in: `SymbolDef` deserializes through this type (`serde(from)`), so every
/// reader (libraries, sheets, project libraries, workspaces) gets the same result.
#[derive(Deserialize)]
struct SymbolDefFile {
    name: String,
    description: String,
    prefix: String,
    default_value: String,
    power: Option<PowerStyle>,
    parts: u8,
    bbox: [[f32; 2]; 2],
    pins: Vec<PinDef>,
    graphics: Vec<SymGraphic>,
    #[serde(default)]
    part_offsets: Vec<[f32; 2]>,
    #[serde(default)]
    alt0_name: String,
    #[serde(default)]
    alternates: Vec<SymbolAlt>,
    #[serde(default)]
    single: Option<SymbolBody>,
    #[serde(default)]
    line_color: Option<[u8; 4]>,
    #[serde(default)]
    show_name_off: bool,
    #[serde(default)]
    icon: IconLook,
}

impl From<SymbolDefFile> for SymbolDef {
    fn from(f: SymbolDefFile) -> Self {
        let mut alternates = f.alternates;
        if let Some(body) = f.single {
            let single = SymbolAlt {
                name: "Single".into(),
                parts: 1,
                pins: body.pins,
                graphics: body.graphics,
                bbox: body.bbox,
                part_offsets: vec![],
            };
            alternates.insert(0, single);
        }
        SymbolDef {
            name: f.name,
            description: f.description,
            prefix: f.prefix,
            default_value: f.default_value,
            power: f.power,
            parts: f.parts,
            bbox: f.bbox,
            pins: f.pins,
            graphics: f.graphics,
            part_offsets: f.part_offsets,
            alt0_name: f.alt0_name,
            alternates,
            line_color: f.line_color,
            show_name_off: f.show_name_off,
            icon: f.icon,
        }
    }
}

/// The gap between the cells of two parts in the automatic layout, in sub-units (2 U).
pub const PART_GAP: f32 = 2.0 * SUB_PER_U;

/// The box of a set of points (sub-units), or None when there are none.
fn points_box(pts: impl IntoIterator<Item = [f32; 2]>) -> Option<[[f32; 2]; 2]> {
    let mut it = pts.into_iter();
    let first = it.next()?;
    Some(it.fold([first, first], |[mn, mx], p| {
        [[mn[0].min(p[0]), mn[1].min(p[1])], [mx[0].max(p[0]), mx[1].max(p[1])]]
    }))
}

/// The two ends of a pin: its tip and the end of its drawn line.
fn pin_points(p: &PinDef) -> [[f32; 2]; 2] {
    let d = pin_dir_vec(p.dir);
    [p.pos, [p.pos[0] + d[0] * p.len, p.pos[1] + d[1] * p.len]]
}

/// The points a graphic reaches: its vertices, a circle's or an arc's box, a text's anchor (a text's width is not
/// measured here; the canvas measures it when it edits the symbol).
pub fn graphic_points(g: &SymGraphic) -> Vec<[f32; 2]> {
    match g {
        SymGraphic::Line { a, b, .. } => vec![*a, *b],
        SymGraphic::Polyline { pts, .. } | SymGraphic::Polygon { pts, .. } => pts.clone(),
        SymGraphic::Rect { min, max, .. } => vec![*min, *max],
        SymGraphic::Circle { c, r, .. } | SymGraphic::Arc { c, r, .. } => vec![[c[0] - r, c[1] - r], [c[0] + r, c[1] + r]],
        SymGraphic::Ellipse { c, r, .. } => vec![[c[0] - r[0], c[1] - r[1]], [c[0] + r[0], c[1] + r[1]]],
        SymGraphic::EllArc { .. } | SymGraphic::Bezier { .. } => g.curve_outline().map_or(vec![], |(p, _)| p),
        SymGraphic::Text { pos, .. } => vec![*pos],
    }
}

/// Moves every point of a graphic by `o` (sub-units).
pub fn shift_graphic(g: &mut SymGraphic, o: [f32; 2]) {
    let sh = |p: &mut [f32; 2]| {
        p[0] += o[0];
        p[1] += o[1];
    };
    match g {
        SymGraphic::Line { a, b, .. } => {
            sh(a);
            sh(b);
        }
        SymGraphic::Polyline { pts, .. } | SymGraphic::Polygon { pts, .. } => pts.iter_mut().for_each(sh),
        SymGraphic::Rect { min, max, .. } => {
            sh(min);
            sh(max);
        }
        SymGraphic::Circle { c, .. } | SymGraphic::Arc { c, .. } | SymGraphic::Ellipse { c, .. } | SymGraphic::EllArc { c, .. } => sh(c),
        SymGraphic::Bezier { pts, .. } => pts.iter_mut().for_each(sh),
        SymGraphic::Text { pos, .. } => sh(pos),
    }
}

/// Puts a graphic into part `part` (0 = common to all parts).
pub fn set_graphic_part(g: &mut SymGraphic, part: u8) {
    match g {
        SymGraphic::Text { part: p, .. } => *p = part,
        g => {
            if let Some(s) = g.style_mut() {
                s.part = part;
            }
        }
    }
}

impl SymbolDef {
    /// The number of parts: `parts`, or the highest part a pin or a graphic names, whichever is more (at least 1).
    pub fn parts_count(&self) -> u8 {
        let used = self
            .pins
            .iter()
            .map(|p| p.part)
            .chain(self.graphics.iter().map(SymGraphic::part))
            .max()
            .unwrap_or(0);
        self.parts.max(used).max(1)
    }

    /// The definition as part `part` shows it. Part 0 is the single-part view of a multi-part symbol (`single_view`);
    /// a symbol without parts borrows the definition as it is. A part k is the pins and graphics common to all
    /// parts or of part k, at their own places.
    pub fn for_part(&self, part: u8) -> Cow<'_, SymbolDef> {
        if part == 0 {
            return if self.parts_count() > 1 {
                Cow::Owned(self.single_view())
            } else {
                Cow::Borrowed(self)
            };
        }
        if self.pins.iter().all(|p| p.shown_in(part)) && self.graphics.iter().all(|g| g.shown_in(part)) {
            return Cow::Borrowed(self);
        }
        let mut def = self.clone();
        def.pins.retain(|p| p.shown_in(part));
        def.graphics.retain(|g| g.shown_in(part));
        // The box is this part's own: its designator and comment sit beside its body, not the whole symbol's.
        if let Some(b) = points_box(def.pins.iter().flat_map(pin_points).chain(def.graphics.iter().flat_map(graphic_points))) {
            def.bbox = b;
        }
        Cow::Owned(def)
    }

    /// The box of part `k`'s cell in the automatic layout: its own pins and graphics, the common graphics, and (for
    /// part 1) the common pins, which are drawn once, at part 1's place. None when the cell is empty.
    fn part_cell(&self, k: u8) -> Option<[[f32; 2]; 2]> {
        let pins = self.pins.iter().filter(|p| p.part == k || (k == 1 && p.part == 0)).flat_map(pin_points);
        let graphics = self.graphics.iter().filter(|g| g.part() == k || g.part() == 0).flat_map(graphic_points);
        points_box(pins.chain(graphics))
    }

    /// The offset of every part (index k-1 for part k), as they are now: the stored `part_offsets`, and for the parts
    /// without one the automatic layout. The automatic layout puts the parts side by side, left to right, on one
    /// row, `PART_GAP` apart, each part's cell right of the furthest cell so far (an empty part is a point there).
    pub fn part_offsets_resolved(&self) -> Vec<[f32; 2]> {
        let mut out = Vec::new();
        let mut right: Option<f32> = None;
        for k in 1..=self.parts_count() {
            let cell = self.part_cell(k).unwrap_or([[0.0; 2]; 2]);
            let off = match self.part_offsets.get(k as usize - 1) {
                Some(o) => *o,
                None => {
                    let x = right.map_or(0.0, |r| r + PART_GAP - cell[0][0]);
                    [x, 0.0]
                }
            };
            let edge = cell[1][0] + off[0];
            right = Some(right.map_or(edge, |r| r.max(edge)));
            out.push(off);
        }
        out
    }

    /// The offset of part `part` (sub-units); part 0 (the common objects) has none.
    pub fn part_offset(&self, part: u8) -> [f32; 2] {
        if part == 0 {
            return [0.0, 0.0];
        }
        self.part_offsets_resolved().get(part as usize - 1).copied().unwrap_or([0.0, 0.0])
    }

    /// Stores `to` as the offset of part `part`. The other parts keep the offsets they have now (the automatic ones
    /// are stored as they are), so only that part moves. Nothing happens for part 0 or a part that does not exist.
    pub fn set_part_offset(&mut self, part: u8, to: [f32; 2]) {
        if part == 0 || part > self.parts_count() {
            return;
        }
        let mut offs = self.part_offsets_resolved();
        offs[part as usize - 1] = to;
        self.part_offsets = offs;
    }

    /// The symbol with its parts apart, as the All canvas draws it: each part's objects moved by its offset, the
    /// common objects where they are. Same objects in the same order as the definition, so an index means the same
    /// object in both.
    pub fn apart(&self) -> SymbolDef {
        let offs = self.part_offsets_resolved();
        let mut def = self.clone();
        for p in def.pins.iter_mut().filter(|p| p.part > 0) {
            let o = offs[p.part as usize - 1];
            p.pos = [p.pos[0] + o[0], p.pos[1] + o[1]];
        }
        for g in def.graphics.iter_mut().filter(|g| g.part() > 0) {
            let o = offs[g.part() as usize - 1];
            shift_graphic(g, o);
        }
        def
    }

    /// The number of alternatives: alternative 0 and `alternates`.
    pub fn alt_count(&self) -> u8 {
        (1 + self.alternates.len()).min(255) as u8
    }

    /// The name of alternative `i` ("Alternative 1" for alternative 0 without a name).
    pub fn alt_name(&self, i: u8) -> String {
        match (i, self.alternates.get((i as usize).wrapping_sub(1))) {
            (0, _) => {
                if self.alt0_name.is_empty() {
                    "Alternative 1".into()
                } else {
                    self.alt0_name.clone()
                }
            }
            (_, Some(a)) if !a.name.is_empty() => a.name.clone(),
            _ => format!("Alternative {}", i as usize + 1),
        }
    }

    /// This symbol's name and values with the given drawing and no alternatives.
    fn plain(&self, parts: u8, pins: Vec<PinDef>, graphics: Vec<SymGraphic>, bbox: [[f32; 2]; 2], part_offsets: Vec<[f32; 2]>) -> SymbolDef {
        SymbolDef {
            name: self.name.clone(),
            description: self.description.clone(),
            prefix: self.prefix.clone(),
            default_value: self.default_value.clone(),
            power: self.power,
            parts,
            bbox,
            pins,
            graphics,
            part_offsets,
            alt0_name: String::new(),
            alternates: vec![],
            line_color: None,
            show_name_off: false,
            icon: Default::default(),
        }
    }

    /// Alternative `i` as a plain definition (no alternatives of its own), with this symbol's name, prefix and
    /// values. An index past the last alternative is alternative 0. A symbol with one alternative borrows itself.
    pub fn alt_def(&self, i: u8) -> Cow<'_, SymbolDef> {
        let alt = if i == 0 { None } else { self.alternates.get(i as usize - 1) };
        match alt {
            Some(a) => Cow::Owned(self.plain(a.parts, a.pins.clone(), a.graphics.clone(), a.bbox, a.part_offsets.clone())),
            None if self.alternates.is_empty() => Cow::Borrowed(self),
            None => Cow::Owned(self.plain(self.parts, self.pins.clone(), self.graphics.clone(), self.bbox, self.part_offsets.clone())),
        }
    }

    /// Stores the plain definition `d` (as `alt_def` gives it, edited) as alternative `i`: its parts, pins, graphics,
    /// box and part offsets. The name of the alternative stays. Nothing happens for an index that does not exist.
    pub fn set_alt(&mut self, i: u8, d: &SymbolDef) {
        if i == 0 {
            self.parts = d.parts;
            self.pins = d.pins.clone();
            self.graphics = d.graphics.clone();
            self.bbox = d.bbox;
            self.part_offsets = d.part_offsets.clone();
        } else if let Some(a) = self.alternates.get_mut(i as usize - 1) {
            a.parts = d.parts;
            a.pins = d.pins.clone();
            a.graphics = d.graphics.clone();
            a.bbox = d.bbox;
            a.part_offsets = d.part_offsets.clone();
        }
    }

    /// Adds an alternative after the last one and returns its index: a copy of alternative `copy_of`, or an empty
    /// alternative (one part, no objects) when `copy_of` is None. Its name is "Alternative N", or "<name> (copy)".
    pub fn add_alt(&mut self, copy_of: Option<u8>) -> u8 {
        let n = self.alt_count();
        let (name, body) = match copy_of {
            Some(i) => {
                let d = self.alt_def(i);
                let name = format!("{} (copy)", self.alt_name(i));
                (
                    name,
                    SymbolAlt {
                        name: String::new(),
                        parts: d.parts,
                        pins: d.pins.clone(),
                        graphics: d.graphics.clone(),
                        bbox: d.bbox,
                        part_offsets: d.part_offsets.clone(),
                    },
                )
            }
            None => (
                format!("Alternative {}", n as usize + 1),
                SymbolAlt {
                    name: String::new(),
                    parts: 1,
                    ..SymbolAlt::default()
                },
            ),
        };
        self.alternates.push(SymbolAlt { name, ..body });
        n
    }

    /// Deletes alternative `i`; the last one cannot be deleted. Alternative 0 is replaced by the first of the others
    /// (its name and parts come with it), so the others move down one index.
    pub fn delete_alt(&mut self, i: u8) -> Result<(), String> {
        if self.alt_count() <= 1 {
            return Err("A symbol keeps at least one alternative".into());
        }
        if i as usize >= self.alt_count() as usize {
            return Err("There is no such alternative".into());
        }
        if i == 0 {
            let first = self.alternates.remove(0);
            self.alt0_name = first.name;
            self.parts = first.parts;
            self.pins = first.pins;
            self.graphics = first.graphics;
            self.bbox = first.bbox;
            self.part_offsets = first.part_offsets;
        } else {
            self.alternates.remove(i as usize - 1);
        }
        Ok(())
    }

    /// Gives alternative `i` the name `name` (an empty name means the default name).
    pub fn rename_alt(&mut self, i: u8, name: &str) {
        if i == 0 {
            self.alt0_name = name.to_string();
        } else if let Some(a) = self.alternates.get_mut(i as usize - 1) {
            a.name = name.to_string();
        }
    }

    /// The definition a placed part draws: part `part` of alternative `alt` (see `for_part`). The one helper every
    /// drawing, connecting and measuring of a placed part goes through.
    pub fn view(&self, alt: u8, part: u8) -> Cow<'_, SymbolDef> {
        match self.alt_def(alt) {
            Cow::Borrowed(d) => d.for_part(part),
            Cow::Owned(d) => Cow::Owned(d.for_part(part).into_owned()),
        }
    }

    /// The single-part view of a multi-part symbol: one symbol with every part in it, each part's objects moved by
    /// its offset. The common pins are drawn once, at part 1's offset (so no pin number is doubled); the common
    /// graphics are drawn once for each part. The result is a symbol with one part and no part marks, and its box
    /// is recomputed.
    pub fn single_view(&self) -> SymbolDef {
        let n = self.parts_count();
        let offs = self.part_offsets_resolved();
        let mut def = self.clone();
        def.pins = self
            .pins
            .iter()
            .map(|p| {
                let mut q = p.clone();
                let o = offs[p.part.max(1) as usize - 1];
                q.pos = [p.pos[0] + o[0], p.pos[1] + o[1]];
                q.part = 0;
                q
            })
            .collect();
        def.graphics = self
            .graphics
            .iter()
            .flat_map(|g| {
                let ks = if g.part() == 0 { 1..=n } else { g.part()..=g.part() };
                ks.map(|k| {
                    let mut h = g.clone();
                    shift_graphic(&mut h, offs[k as usize - 1]);
                    set_graphic_part(&mut h, 0);
                    h
                })
                .collect::<Vec<_>>()
            })
            .collect();
        def.parts = 1;
        def.part_offsets.clear();
        if let Some(b) = points_box(def.pins.iter().flat_map(pin_points).chain(def.graphics.iter().flat_map(graphic_points))) {
            def.bbox = b;
        }
        def
    }
}

/// The order of pin numbers: by their number when they are numbers, then as text.
fn pin_order(number: &str) -> (u64, String) {
    (number.trim().parse::<u64>().unwrap_or(u64::MAX), number.to_string())
}

/// The pins of `pins` by number, in pin-number order (the first pin of a number wins).
fn pins_by_number(pins: &[PinDef]) -> BTreeMap<(u64, String), &PinDef> {
    let mut map = BTreeMap::new();
    for p in pins {
        map.entry(pin_order(&p.number)).or_insert(p);
    }
    map
}

/// "pin 7" or "pins 7, 8": the words for a list of pin numbers.
fn pin_list(numbers: &[&str]) -> String {
    let word = if numbers.len() == 1 { "pin" } else { "pins" };
    format!("{word} {}", numbers.join(", "))
}

/// Whether every alternative of `def` has the same pins as alternative 0, or the message why not. The pins are
/// compared by number: each number of alternative 0 must be in every other alternative and the other way round,
/// with the same name and electrical type. A pin common to all parts is one pin (it counts once in its alternative).
/// The message names the alternative: "Alternative 'Single' lacks pins 7, 8; ...". None for a symbol with one
/// alternative.
pub fn pin_mismatch(def: &SymbolDef) -> Option<String> {
    if def.alternates.is_empty() {
        return None;
    }
    let base_name = def.alt_name(0);
    let base_def = def.alt_def(0);
    let base = pins_by_number(&base_def.pins);
    let mut msgs = Vec::new();
    for i in 1..def.alt_count() {
        let alt_def = def.alt_def(i);
        let name = def.alt_name(i);
        let pins = pins_by_number(&alt_def.pins);
        let missing: Vec<&str> = base.iter().filter(|(k, _)| !pins.contains_key(*k)).map(|(_, p)| p.number.as_str()).collect();
        let extra: Vec<&str> = pins.iter().filter(|(k, _)| !base.contains_key(*k)).map(|(_, p)| p.number.as_str()).collect();
        if !missing.is_empty() {
            msgs.push(format!("Alternative '{name}' lacks {}", pin_list(&missing)));
        }
        if !extra.is_empty() {
            msgs.push(format!("Alternative '{name}' has extra {}", pin_list(&extra)));
        }
        for (k, p) in &base {
            let Some(s) = pins.get(k) else { continue };
            if p.name != s.name {
                msgs.push(format!("pin {} is named {} in '{base_name}' and {} in '{name}'", p.number, p.name, s.name));
            }
            if p.ptype != s.ptype {
                msgs.push(format!("pin {} is type {:?} in '{base_name}' and {:?} in '{name}'", p.number, p.ptype, s.ptype));
            }
        }
    }
    (!msgs.is_empty()).then(|| msgs.join("; "))
}

impl Sheet {
    /// Adds the built-in definition of `name` when the sheet does not have it yet.
    pub fn use_symbol(&mut self, name: &str) {
        if !self.symbols.contains_key(name) {
            if let Some(def) = builtin_symbol(name) {
                self.symbols.insert(name.to_string(), def);
            }
        }
    }

    /// Makes sure every part's symbol definition is in the sheet.
    pub fn ensure_defs(&mut self) {
        let names: Vec<String> = self.parts.iter().map(|p| p.symbol.clone()).collect();
        for n in names {
            self.use_symbol(&n);
        }
    }

    pub fn symbol_of(&self, part: &super::Part) -> Option<&SymbolDef> {
        self.symbols.get(&part.symbol)
    }

    pub fn is_power(&self, part: &super::Part) -> bool {
        self.symbol_of(part).is_some_and(|d| d.power.is_some())
    }

    pub fn prefix_of(&self, part: &super::Part) -> &str {
        self.symbol_of(part).map_or("", |d| d.prefix.as_str())
    }
}

/// Names of the built-in symbols, in the order of the Place toolbar. The first eight are the
/// symbols of the first versions; the power symbols after them are the variants of the schematic
/// tool bar's power port drop-down (`app/toolbar_sch.rs`), drawn by us.
pub const SYMBOL_NAMES: [&str; 18] = [
    "Resistor",
    "Capacitor",
    "Inductor",
    "Diode",
    "Integrated Circuit",
    "Ground Port",
    "Power Port",
    "Sheet Port",
    "Power Port +12",
    "Power Port +5",
    "Power Port -5",
    "Bar Port",
    "Arrow Port",
    "Wave Port",
    "Circle Port",
    "Signal Ground",
    "Earth Port",
    super::test_point::TEST_POINT,
];

/// The names the first versions gave the symbol kinds (`"kind": "Chip"`), with their current names.
pub const LEGACY_SYMBOLS: [(&str, &str); 8] = [
    ("Resistor", "Resistor"),
    ("Capacitor", "Capacitor"),
    ("Inductor", "Inductor"),
    ("Diode", "Diode"),
    ("Chip", "Integrated Circuit"),
    ("Ground", "Ground Port"),
    ("Power", "Power Port"),
    ("Port", "Sheet Port"),
];

/// The current name of a symbol named by its first-version kind (`"Chip"` -> `"Integrated Circuit"`).
pub fn legacy_symbol_name(old: &str) -> Option<&'static str> {
    LEGACY_SYMBOLS.iter().find(|(o, _)| *o == old).map(|(_, n)| *n)
}

/// Converts a v1 part (`"kind": "<old kind>"`) into the v2 form (`"symbol": "<name>"`).
pub fn migrate_sheet_v1_v2(sheet: &mut serde_json::Value) {
    let Some(parts) = sheet.get_mut("parts").and_then(|p| p.as_array_mut()) else {
        return;
    };
    for part in parts {
        let Some(o) = part.as_object_mut() else { continue };
        let Some(kind) = o.remove("kind") else { continue };
        if let Some(name) = kind.as_str().and_then(legacy_symbol_name) {
            o.insert("symbol".into(), name.into());
        }
    }
}

fn pin(number: &str, name: &str, ptype: PinType, pos: [f32; 2], len: f32, dir: u8, show_number: bool) -> PinDef {
    PinDef {
        number: number.into(),
        name: name.into(),
        ptype,
        pos,
        len,
        dir,
        show_number,
        show_name: false,
        part: 0,
    }
}

fn two_terminal(name: &str, len: f32, names: [&str; 2]) -> SymbolDef {
    let pins = vec![
        pin("1", names[0], PinType::Passive, [-20.0, 0.0], len, 0, false),
        pin("2", names[1], PinType::Passive, [20.0, 0.0], len, 2, false),
    ];
    let graphics = match name {
        "Resistor" => {
            let mut pts = vec![[-10.0, 0.0]];
            for i in 0..6 {
                let x = -10.0 + 20.0 * (i as f32 + 0.5) / 6.0;
                pts.push([x, if i % 2 == 0 { -4.0 } else { 4.0 }]);
            }
            pts.push([10.0, 0.0]);
            vec![SymGraphic::Polyline {
                pts,
                stroke: SymStroke::Line,
                style: Default::default(),
            }]
        }
        "Capacitor" => vec![
            SymGraphic::Line {
                a: [-3.0, -8.0],
                b: [-3.0, 8.0],
                stroke: SymStroke::Thick16,
                style: Default::default(),
            },
            SymGraphic::Line {
                a: [3.0, -8.0],
                b: [3.0, 8.0],
                stroke: SymStroke::Thick16,
                style: Default::default(),
            },
        ],
        "Inductor" => {
            let mut pts = vec![];
            for h in 0..4 {
                let cx = -9.0 + 6.0 * h as f32;
                for s in 0..=8 {
                    let a = std::f32::consts::PI * (1.0 + s as f32 / 8.0);
                    pts.push([cx + 3.0 * a.cos(), 3.0 * a.sin()]);
                }
            }
            vec![SymGraphic::Polyline {
                pts,
                stroke: SymStroke::Line,
                style: Default::default(),
            }]
        }
        "Diode" => vec![
            SymGraphic::Polygon {
                pts: vec![[-6.0, -7.0], [6.0, 0.0], [-6.0, 7.0]],
                filled: true,
                style: Default::default(),
            },
            SymGraphic::Line {
                a: [6.0, -7.0],
                b: [6.0, 7.0],
                stroke: SymStroke::Line,
                style: Default::default(),
            },
        ],
        _ => unreachable!("two-terminal symbol expected"),
    };
    SymbolDef {
        name: name.into(),
        description: name.into(),
        prefix: String::new(),
        default_value: String::new(),
        power: None,
        parts: 1,
        bbox: [[-20.0, -9.0], [20.0, 9.0]],
        pins,
        graphics,
        part_offsets: vec![],
        alt0_name: String::new(),
        alternates: vec![],
        line_color: None,
        show_name_off: false,
        icon: Default::default(),
    }
}

fn chip() -> SymbolDef {
    // Left pins 1..4 top to bottom, then right pins 5..8 bottom to top.
    let mut pins = vec![];
    let left = (0..4).map(|i| [-40.0, -30.0 + 20.0 * i as f32]);
    let right = (0..4).rev().map(|i| [40.0, -30.0 + 20.0 * i as f32]);
    for (n, tip) in left.chain(right).enumerate() {
        let (len, dir) = if tip[0] < 0.0 { (10.0, 0) } else { (10.0, 2) };
        pins.push(pin(&(n + 1).to_string(), "", PinType::Passive, tip, len, dir, true));
    }
    SymbolDef {
        name: "Integrated Circuit".into(),
        description: "Integrated Circuit".into(),
        prefix: String::new(),
        default_value: String::new(),
        power: None,
        parts: 1,
        bbox: [[-40.0, -40.0], [40.0, 40.0]],
        pins,
        graphics: vec![SymGraphic::Polygon {
            pts: vec![[-30.0, -40.0], [30.0, -40.0], [30.0, 40.0], [-30.0, 40.0]],
            filled: true,
            style: Default::default(),
        }],
        part_offsets: vec![],
        alt0_name: String::new(),
        alternates: vec![],
        line_color: None,
        show_name_off: false,
        icon: Default::default(),
    }
}

fn power_object(name: &str) -> SymbolDef {
    let line = |a: [f32; 2], b: [f32; 2]| SymGraphic::Line {
        a,
        b,
        stroke: SymStroke::Line,
        style: Default::default(),
    };
    // The net name under a ground symbol: anchored at its top centre.
    let name_below = |y: f32| SymGraphic::Text {
        pos: [0.0, y],
        text: "{value}".into(),
        size: 8.0,
        align: TextAlign::CenterCenter,
        style: Some(TextStyle {
            align: TbAlign::Center,
            valign: TbVAlign::Top,
            ..TextStyle::default()
        }),
        part: 0,
        rot: 0,
        upright: false,
    };
    // The net name above a power symbol: anchored at its bottom centre.
    let name_above = |y: f32| SymGraphic::Text {
        pos: [0.0, y],
        text: "{value}".into(),
        size: 8.0,
        align: TextAlign::CenterBottom,
        style: None,
        part: 0,
        rot: 0,
        upright: false,
    };
    // The standard drawings of Arrow, Wave, Earth, Ground, Circle Port and Signal Ground are the user's own
    // (PowerPorts.json, format 3; `tests/fixtures/power_ports_user_v3.json`). The boxes are the ones the editor
    // worked out for them (net name included); `power_ports::same_drawing` does not compare them.
    let (style, bbox, pin_def, graphics) = match name {
        "Ground Port" => (
            PowerStyle::Ground,
            [[-10.0, 0.0], [10.0, 28.402737]],
            pin("1", "", PinType::Power, [0.0, 0.0], 10.0, 1, false),
            vec![
                line([-10.0, 10.0], [10.0, 10.0]),
                line([-6.0, 13.5], [6.0, 13.5]),
                line([-2.0, 17.0], [2.0, 17.0]),
                name_below(19.0),
            ],
        ),
        "Power Port" | "Power Port +12" | "Power Port +5" | "Power Port -5" => (
            PowerStyle::Power,
            [[-10.0, -20.0], [10.0, 0.0]],
            pin("1", "", PinType::Power, [0.0, 0.0], 10.0, 3, false),
            vec![
                SymGraphic::Line {
                    a: [-10.0, -10.0],
                    b: [10.0, -10.0],
                    stroke: SymStroke::Thick14,
                    style: Default::default(),
                },
                name_above(-12.0),
            ],
        ),
        // Estimated: the power symbols of the tool bar's
        // drop-down. Power-style ones carry their net name as text, like the Power Port.
        "Bar Port" => (
            PowerStyle::Power,
            [[-10.0, -20.0], [10.0, 0.0]],
            pin("1", "", PinType::Power, [0.0, 0.0], 10.0, 3, false),
            vec![
                SymGraphic::Line {
                    a: [-10.0, -10.0],
                    b: [10.0, -10.0],
                    stroke: SymStroke::Thick16,
                    style: Default::default(),
                },
                name_above(-12.0),
            ],
        ),
        // A hollow head on the stem, the net name above it.
        "Arrow Port" => (
            PowerStyle::Power,
            [[-8.001844, -28.402737], [8.001844, 0.0]],
            pin("1", "", PinType::Power, [0.0, 0.0], 10.0, 3, false),
            vec![
                SymGraphic::Polygon {
                    pts: vec![[0.0, -17.0], [-4.0, -10.0], [4.0, -10.0]],
                    filled: false,
                    style: SymStyle {
                        fill: Some(FillMode::None),
                        ..Default::default()
                    },
                },
                name_above(-19.0),
            ],
        ),
        // A wave on the rail, the net name above it.
        "Wave Port" => (
            PowerStyle::Power,
            [[-10.0, -24.402737], [10.0, 0.0]],
            pin("1", "", PinType::Power, [0.0, 0.0], 10.0, 3, false),
            vec![
                SymGraphic::Polyline {
                    pts: vec![[-10.0, -10.0], [-5.0, -13.0], [0.0, -10.0], [5.0, -7.0], [10.0, -10.0]],
                    stroke: SymStroke::Thick14,
                    style: Default::default(),
                },
                name_above(-15.0),
            ],
        ),
        // A ring on the stem, the net name above it.
        "Circle Port" => (
            PowerStyle::Power,
            [[-8.001844, -29.402737], [8.001844, 0.0]],
            pin("1", "", PinType::Power, [0.0, 0.0], 10.0, 3, false),
            vec![
                SymGraphic::Circle {
                    c: [0.0, -14.0],
                    r: 4.0,
                    filled: false,
                    style: Default::default(),
                },
                name_above(-20.0),
            ],
        ),
        // A hollow triangle under the pin, the net name under it.
        "Signal Ground" => (
            PowerStyle::Ground,
            [[-8.303958, 0.0], [8.303958, 29.402737]],
            pin("1", "", PinType::Power, [0.0, 0.0], 10.0, 1, false),
            vec![
                SymGraphic::Polygon {
                    pts: vec![[-7.0, 10.0], [7.0, 10.0], [0.0, 18.0]],
                    filled: false,
                    style: Default::default(),
                },
                name_below(20.0),
            ],
        ),
        // A bar with three slanted strokes under it (chassis earth), the net name under it.
        "Earth Port" => (
            PowerStyle::Ground,
            [[-10.0, 0.0], [10.0, 29.402737]],
            pin("1", "", PinType::Power, [0.0, 0.0], 10.0, 1, false),
            vec![
                line([-10.0, 10.0], [10.0, 10.0]),
                name_below(20.0),
                line([-4.0, 11.0], [-10.0, 18.0]),
                line([2.0, 11.0], [-4.0, 18.0]),
                line([8.0, 11.0], [2.0, 18.0]),
            ],
        ),
        _ => (
            PowerStyle::Port,
            [[0.0, -6.0], [40.0, 6.0]],
            // The port has no drawn pin line: the tip is the connection point only.
            pin("1", "", PinType::Passive, [0.0, 0.0], 0.0, 0, false),
            vec![
                SymGraphic::Polygon {
                    pts: vec![[0.0, -5.0], [32.0, -5.0], [40.0, 0.0], [32.0, 5.0], [0.0, 5.0]],
                    filled: true,
                    style: Default::default(),
                },
                SymGraphic::Text {
                    pos: [17.0, 0.0],
                    text: "{value}".into(),
                    size: 7.0,
                    align: TextAlign::CenterCenter,
                    style: None,
                    part: 0,
                    rot: 0,
                    upright: false,
                },
            ],
        ),
    };
    SymbolDef {
        name: name.into(),
        description: name.into(),
        prefix: String::new(),
        default_value: String::new(),
        power: Some(style),
        parts: 1,
        bbox,
        pins: vec![pin_def],
        graphics,
        part_offsets: vec![],
        alt0_name: String::new(),
        alternates: vec![],
        line_color: None,
        show_name_off: false,
        icon: Default::default(),
    }
}

/// The test point (`model::test_point`): a part with one pin, drawn as a target (a ring with a dot in its centre) on a
/// short stem. The pin's tip, at the origin, is the connection point under the stem.
fn test_point() -> SymbolDef {
    SymbolDef {
        name: super::test_point::TEST_POINT.into(),
        description: "Test point: a pad for probing the board's signal".into(),
        prefix: String::new(),
        default_value: String::new(),
        power: None,
        parts: 1,
        bbox: [[-5.0, -20.0], [5.0, 0.0]],
        pins: vec![pin("1", "", PinType::Passive, [0.0, 0.0], 10.0, 3, false)],
        graphics: vec![
            SymGraphic::Circle {
                c: [0.0, -15.0],
                r: 5.0,
                filled: false,
                style: Default::default(),
            },
            SymGraphic::Circle {
                c: [0.0, -15.0],
                r: 1.5,
                filled: true,
                style: Default::default(),
            },
        ],
        part_offsets: vec![],
        alt0_name: String::new(),
        alternates: vec![],
        line_color: None,
        show_name_off: false,
        icon: Default::default(),
    }
}

/// The built-in definition of the symbol `name` (one of `SYMBOL_NAMES`).
fn builtin_for(name: &str) -> SymbolDef {
    let mut def = match name {
        super::test_point::TEST_POINT => test_point(),
        "Resistor" => two_terminal(name, 10.0, ["", ""]),
        "Capacitor" => two_terminal(name, 17.0, ["", ""]),
        "Inductor" => two_terminal(name, 8.0, ["", ""]),
        "Diode" => two_terminal(name, 14.0, ["A", "K"]),
        "Integrated Circuit" => chip(),
        _ => power_object(name),
    };
    let (prefix, default_value) = match name {
        "Resistor" => ("R", "10k"),
        "Capacitor" => ("C", "100n"),
        "Inductor" => ("L", "10u"),
        "Diode" => ("D", "1N4148"),
        "Integrated Circuit" => ("U", "IC"),
        "Ground Port" | "Signal Ground" | "Earth Port" => ("", "GND"),
        "Power Port" | "Bar Port" | "Arrow Port" | "Wave Port" | "Circle Port" => ("", "VCC"),
        "Power Port +12" => ("", "+12"),
        "Power Port +5" => ("", "+5"),
        "Power Port -5" => ("", "-5"),
        // The comment of a test point is the name of its pin's net (`netlist::test_point`), not typed.
        super::test_point::TEST_POINT => (super::test_point::PREFIX, ""),
        _ => ("", "PORT"),
    };
    def.prefix = prefix.into();
    def.default_value = default_value.into();
    def
}

/// The eight symbols of the first versions, as definitions, in the order of `SYMBOL_NAMES`.
pub fn builtin_symbols() -> Vec<SymbolDef> {
    SYMBOL_NAMES.iter().map(|n| builtin_for(n)).collect()
}

/// The built-in definition called `name`, if there is one.
pub fn builtin_symbol(name: &str) -> Option<SymbolDef> {
    SYMBOL_NAMES.contains(&name).then(|| builtin_for(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pins_of(name: &str) -> Vec<[f32; 2]> {
        builtin_symbol(name).unwrap().pins.iter().map(|p| p.pos).collect()
    }

    #[test]
    fn there_are_unique_builtins() {
        let defs = builtin_symbols();
        assert_eq!(defs.len(), 18);
        let names: std::collections::BTreeSet<&str> = defs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names.len(), 18);
        assert!(names.contains("Integrated Circuit") && names.contains("Sheet Port"));
        // the eight first symbols keep their places (the KiCad tests index them)
        assert_eq!(SYMBOL_NAMES[5], "Ground Port");
        assert_eq!(SYMBOL_NAMES[7], "Sheet Port");
    }

    #[test]
    fn the_test_point_is_a_one_pin_part_with_prefix_tp() {
        let d = builtin_symbol(super::super::test_point::TEST_POINT).expect("built-in test point");
        assert_eq!(d.power, None, "a part, not a power port");
        assert_eq!(d.prefix, "TP");
        assert_eq!(d.default_value, "", "its comment is its net's name");
        assert_eq!(d.pins.len(), 1);
        assert_eq!(d.pins[0].pos, [0.0, 0.0], "the connection point is the origin");
        assert!(d.graphics.iter().any(|g| matches!(g, SymGraphic::Circle { filled: false, .. })), "the ring");
        assert!(d.graphics.iter().any(|g| matches!(g, SymGraphic::Circle { filled: true, .. })), "the dot");
        assert!(!crate::power_ports::is_builtin(&d.name), "not one of the power ports");
    }

    #[test]
    fn power_variants_are_power_objects_with_their_net_names() {
        let net = |name: &str| builtin_symbol(name).unwrap().default_value;
        for name in [
            "Power Port +12",
            "Power Port +5",
            "Power Port -5",
            "Bar Port",
            "Arrow Port",
            "Wave Port",
            "Circle Port",
        ] {
            let d = builtin_symbol(name).unwrap();
            assert_eq!(d.power, Some(PowerStyle::Power), "{name}");
            assert_eq!(d.pins.len(), 1, "{name}");
            assert!(
                d.graphics.iter().any(|g| matches!(g, SymGraphic::Text { text, .. } if text == "{value}")),
                "{name} shows its net"
            );
        }
        assert_eq!(net("Power Port +12"), "+12");
        assert_eq!(net("Power Port +5"), "+5");
        assert_eq!(net("Power Port -5"), "-5");
        for name in ["Signal Ground", "Earth Port"] {
            assert_eq!(builtin_symbol(name).unwrap().power, Some(PowerStyle::Ground), "{name}");
            assert_eq!(net(name), "GND", "{name}");
        }
    }

    #[test]
    fn builtin_pins_match_the_old_geometry() {
        let two = [[-20.0, 0.0], [20.0, 0.0]];
        for name in ["Resistor", "Capacitor", "Inductor", "Diode"] {
            assert_eq!(pins_of(name), two, "{name}");
        }
        assert_eq!(
            pins_of("Integrated Circuit"),
            vec![
                [-40.0, -30.0],
                [-40.0, -10.0],
                [-40.0, 10.0],
                [-40.0, 30.0],
                [40.0, 30.0],
                [40.0, 10.0],
                [40.0, -10.0],
                [40.0, -30.0]
            ]
        );
        for name in ["Ground Port", "Power Port", "Sheet Port"] {
            assert_eq!(pins_of(name), vec![[0.0, 0.0]], "{name}");
        }
    }

    #[test]
    fn builtin_bboxes_match_the_old_geometry() {
        let bbox = |name: &str| builtin_symbol(name).unwrap().bbox;
        for name in ["Resistor", "Capacitor", "Inductor", "Diode"] {
            assert_eq!(bbox(name), [[-20.0, -9.0], [20.0, 9.0]], "{name}");
        }
        assert_eq!(bbox("Integrated Circuit"), [[-40.0, -40.0], [40.0, 40.0]]);
        assert_eq!(bbox("Ground Port"), [[-10.0, 0.0], [10.0, 28.402737]], "the net name under the bars counts");
        assert_eq!(bbox("Power Port"), [[-10.0, -20.0], [10.0, 0.0]]);
        assert_eq!(bbox("Sheet Port"), [[0.0, -6.0], [40.0, 6.0]]);
    }

    #[test]
    fn power_styles_and_prefixes() {
        assert_eq!(builtin_symbol("Ground Port").unwrap().power, Some(PowerStyle::Ground));
        assert_eq!(builtin_symbol("Power Port").unwrap().power, Some(PowerStyle::Power));
        assert_eq!(builtin_symbol("Sheet Port").unwrap().power, Some(PowerStyle::Port));
        assert_eq!(builtin_symbol("Resistor").unwrap().power, None);
        assert_eq!(builtin_symbol("Integrated Circuit").unwrap().prefix, "U");
        assert!(builtin_symbol("Nope").is_none());
    }

    #[test]
    fn symbol_def_survives_a_serde_round_trip() {
        for def in builtin_symbols() {
            let json = serde_json::to_string(&def).unwrap();
            let back: SymbolDef = serde_json::from_str(&json).unwrap();
            assert_eq!(back, def, "{}", def.name);
        }
    }

    #[test]
    fn migrate_renames_kind_to_symbol() {
        let mut v = serde_json::json!({
            "title": "t",
            "parts": [
                {"kind": "Resistor", "pos": [1.0, 2.0], "rot": 0, "designator": "R1", "value": "10k"},
                {"kind": "Chip", "pos": [0.0, 0.0], "rot": 0, "designator": "U1", "value": "IC"},
                {"kind": "Port", "pos": [0.0, 0.0], "rot": 0, "designator": "", "value": "OUT"}
            ]
        });
        migrate_sheet_v1_v2(&mut v);
        let parts = v["parts"].as_array().unwrap();
        assert_eq!(parts[0]["symbol"], "Resistor");
        assert_eq!(parts[1]["symbol"], "Integrated Circuit");
        assert_eq!(parts[2]["symbol"], "Sheet Port");
        assert!(parts.iter().all(|p| p.get("kind").is_none()));
        assert_eq!(parts[0]["designator"], "R1");
    }
}

#[cfg(test)]
mod style_tests {
    use super::*;

    #[test]
    fn an_old_closed_shape_reads_its_filled_flag_as_the_body_fill() {
        let old = r#"{"Rect":{"min":[0.0,0.0],"max":[4.0,4.0],"filled":true}}"#;
        let g: SymGraphic = serde_json::from_str(old).unwrap();
        match &g {
            SymGraphic::Rect { filled, style, .. } => {
                assert!(*filled);
                assert_eq!(style, &SymStyle::default());
                assert_eq!(style.fill_mode(*filled), FillMode::Body);
            }
            _ => panic!("a rectangle"),
        }
        // Written again without the style fields: the same file as before.
        let back = serde_json::to_string(&g).unwrap();
        assert_eq!(back, old);
    }

    #[test]
    fn style_fields_survive_a_round_trip_and_stay_out_of_plain_files() {
        let style = SymStyle {
            width: Some(0.2),
            fill: Some(FillMode::Border),
            fill_color: None,
            line_color: Some([200, 30, 30, 255]),
            ..SymStyle::default()
        };
        let g = SymGraphic::Circle {
            c: [1.0, 2.0],
            r: 3.0,
            filled: false,
            style: style.clone(),
        };
        let json = serde_json::to_string(&g).unwrap();
        assert!(json.contains("\"width\":0.2") && json.contains("\"fill\":\"Border\"") && json.contains("line_color"));
        assert!(!json.contains("fill_color"), "unset colours are left out");
        let back: SymGraphic = serde_json::from_str(&json).unwrap();
        assert_eq!(back, g);
        assert_eq!(style.fill_mode(false), FillMode::Border, "the explicit fill wins over the flag");
    }

    #[test]
    fn the_fill_mode_defaults_from_the_flag_when_not_given() {
        assert_eq!(SymStyle::default().fill_mode(true), FillMode::Body);
        assert_eq!(SymStyle::default().fill_mode(false), FillMode::None);
        let s = SymStyle {
            fill: Some(FillMode::None),
            ..SymStyle::default()
        };
        assert_eq!(s.fill_mode(true), FillMode::None);
    }
}

#[cfg(test)]
mod part_tests {
    use super::*;

    fn pin(number: &str, pos: [f32; 2], part: u8) -> PinDef {
        PinDef {
            number: number.into(),
            name: String::new(),
            ptype: PinType::Passive,
            pos,
            len: 10.0,
            dir: 2,
            show_number: true,
            show_name: false,
            part,
        }
    }

    fn line(a: f32, part: u8) -> SymGraphic {
        SymGraphic::Line {
            a: [a, 0.0],
            b: [a, 10.0],
            stroke: SymStroke::Line,
            style: SymStyle { part, ..SymStyle::default() },
        }
    }

    /// A quad gate: four parts, each with its own pin and line, and one common pin (the supply, part 0).
    fn quad() -> SymbolDef {
        let mut pins: Vec<PinDef> = (1..=4u8).map(|k| pin(&k.to_string(), [0.0, k as f32 * 10.0], k)).collect();
        pins.push(pin("5", [0.0, -10.0], 0));
        SymbolDef {
            name: "Quad".into(),
            description: String::new(),
            prefix: "U".into(),
            default_value: String::new(),
            power: None,
            parts: 4,
            bbox: [[-10.0, -20.0], [20.0, 50.0]],
            part_offsets: vec![],
            alt0_name: String::new(),
            alternates: vec![],
            pins,
            graphics: vec![
                SymGraphic::Text {
                    pos: [0.0, 0.0],
                    text: "{value}".into(),
                    size: 2.0,
                    align: TextAlign::LeftCenter,
                    style: None,
                    part: 0,
                    rot: 0,
                    upright: false,
                },
                line(1.0, 0),
                line(2.0, 1),
                line(3.0, 2),
                line(4.0, 3),
                line(5.0, 4),
            ],
            line_color: None,
            show_name_off: false,
            icon: Default::default(),
        }
    }

    #[test]
    fn part_letters_are_a_to_z_then_numbers() {
        assert_eq!(part_letter(0), "");
        assert_eq!(part_letter(1), "A");
        assert_eq!(part_letter(2), "B");
        assert_eq!(part_letter(26), "Z");
        assert_eq!(part_letter(27), "27");
    }

    #[test]
    fn parts_count_is_the_larger_of_the_declared_and_the_used_parts() {
        let mut d = quad();
        assert_eq!(d.parts_count(), 4);
        d.parts = 1;
        assert_eq!(d.parts_count(), 4, "the parts the pins name count too");
        d.pins.clear();
        d.graphics.clear();
        assert_eq!(d.parts_count(), 1, "never less than one");
    }

    #[test]
    fn a_part_shows_its_own_pins_and_graphics_and_the_common_ones() {
        let d = quad();
        let b = d.for_part(2);
        let nums: Vec<&str> = b.pins.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(nums, ["2", "5"], "its pin and the common one");
        // Its line and the common text; the other lines are gone.
        assert_eq!(b.graphics.len(), 3);
        assert!(b.graphics.iter().all(|g| g.shown_in(2)));
        assert_eq!(b.graphics.iter().filter(|g| matches!(g, SymGraphic::Line { .. })).count(), 2);
    }

    #[test]
    fn a_symbol_with_one_part_and_a_single_part_borrow_the_definition() {
        let mut one = quad();
        one.pins.retain(|p| p.part == 0);
        one.graphics.retain(|g| g.part() == 0);
        one.parts = 1;
        assert!(matches!(one.for_part(0), std::borrow::Cow::Borrowed(_)), "one part: as it is");
        let d = quad();
        assert!(matches!(d.for_part(0), std::borrow::Cow::Owned(_)), "several parts: the single-part view");
    }

    /// The box of part `k`'s cell, moved to its offset.
    fn placed_cell(d: &SymbolDef, k: u8) -> [[f32; 2]; 2] {
        let c = d.part_cell(k).unwrap();
        let o = d.part_offset(k);
        [[c[0][0] + o[0], c[0][1] + o[1]], [c[1][0] + o[0], c[1][1] + o[1]]]
    }

    #[test]
    fn the_default_layout_puts_the_parts_apart_side_by_side() {
        let d = quad();
        for a in 1..=4u8 {
            for b in a + 1..=4 {
                let (ca, cb) = (placed_cell(&d, a), placed_cell(&d, b));
                let apart = ca[1][0] < cb[0][0] || cb[1][0] < ca[0][0];
                assert!(apart, "parts {a} and {b} overlap: {ca:?} {cb:?}");
            }
        }
        // Left to right, with the gap between the cells.
        assert_eq!(d.part_offset(1), [0.0, 0.0], "the first part stays where it is");
        let gap = placed_cell(&d, 2)[0][0] - placed_cell(&d, 1)[1][0];
        assert!((gap - PART_GAP).abs() < 1e-3, "gap {gap}");
    }

    #[test]
    fn the_single_view_holds_every_part_once_each_at_its_offset() {
        let d = quad();
        let offs = d.part_offsets_resolved();
        assert_eq!(offs.len(), 4);
        let s = d.for_part(0);
        assert_eq!(s.parts_count(), 1);
        assert!(s.pins.iter().all(|p| p.part == 0) && s.graphics.iter().all(|g| g.part() == 0));
        // Four own pins and the common pin once: 5 pins, the common one at part 1's offset.
        assert_eq!(s.pins.len(), 5);
        let common = s.pins.iter().find(|p| p.number == "5").unwrap();
        assert_eq!(common.pos, [0.0 + offs[0][0], -10.0 + offs[0][1]]);
        for k in 1..=4usize {
            let pin = s.pins.iter().find(|p| p.number == k.to_string()).unwrap();
            assert_eq!(pin.pos, [offs[k - 1][0], k as f32 * 10.0 + offs[k - 1][1]], "pin {k}");
        }
        // The common text is drawn once for each part; each part's own line once.
        assert_eq!(s.graphics.iter().filter(|g| matches!(g, SymGraphic::Text { .. })).count(), 4);
        assert_eq!(s.graphics.iter().filter(|g| matches!(g, SymGraphic::Line { .. })).count(), 4 + 4);
        // The box is recomputed from the single view.
        assert!(s.bbox[1][0] > d.bbox[1][0], "the single view is wider than one part");
    }

    #[test]
    fn set_part_offset_moves_that_part_and_keeps_the_others() {
        let mut d = quad();
        let before = d.part_offsets_resolved();
        d.set_part_offset(3, [40.0, -5.0]);
        let after = d.part_offsets_resolved();
        assert_eq!(after[2], [40.0, -5.0]);
        for k in [0usize, 1, 3] {
            assert_eq!(after[k], before[k], "part {} keeps its offset", k + 1);
        }
        d.set_part_offset(0, [9.0, 9.0]);
        assert_eq!(d.part_offsets_resolved(), after, "part 0 has no offset");
    }

    #[test]
    fn apart_moves_the_parts_and_keeps_the_common_objects_where_they_are() {
        let d = quad();
        let offs = d.part_offsets_resolved();
        let a = d.apart();
        assert_eq!(a.pins.len(), d.pins.len(), "the same objects in the same order");
        assert_eq!(a.pins[4].pos, d.pins[4].pos, "the common pin stays");
        assert_eq!(a.pins[1].pos, [d.pins[1].pos[0] + offs[1][0], d.pins[1].pos[1] + offs[1][1]]);
    }

    #[test]
    fn a_symbol_without_offsets_writes_none_and_stored_offsets_survive_a_save() {
        let d = quad();
        let text = serde_json::to_string(&d).unwrap();
        assert!(!text.contains("part_offsets"), "no offsets written when there are none");
        let back: SymbolDef = serde_json::from_str(&text).unwrap();
        assert!(back.part_offsets.is_empty());
        assert_eq!(back, d);
        let mut moved = quad();
        moved.set_part_offset(2, [5.0, 0.0]);
        let back: SymbolDef = serde_json::from_str(&serde_json::to_string(&moved).unwrap()).unwrap();
        assert_eq!(back.part_offsets, moved.part_offsets);
    }

    #[test]
    fn old_files_read_every_graphic_and_pin_as_common() {
        let old = r#"{"name":"Old","description":"","prefix":"U","default_value":"","power":null,"parts":1,
            "bbox":[[0,0],[10,10]],
            "pins":[{"number":"1","name":"A","ptype":"Input","pos":[0,0],"len":10,"dir":2,"show_number":true,"show_name":true}],
            "graphics":[{"Rect":{"min":[0,0],"max":[10,10],"filled":false}}]}"#;
        let d: SymbolDef = serde_json::from_str(old).unwrap();
        assert_eq!(d.pins[0].part, 0);
        assert_eq!(d.graphics[0].part(), 0);
        assert!(d.graphics[0].shown_in(3));
        // Written again, a common graphic keeps the old form: no part field appears on it.
        assert!(!serde_json::to_string(&d.graphics).unwrap().contains("\"part\""));
    }

    #[test]
    fn a_graphic_part_round_trips() {
        let g = line(7.0, 2);
        let json = serde_json::to_string(&g).unwrap();
        assert!(json.contains("\"part\":2"));
        let back: SymGraphic = serde_json::from_str(&json).unwrap();
        assert_eq!(back.part(), 2);
    }
}

#[cfg(test)]
mod text_geometry_tests {
    use super::*;

    fn pin(pos: [f32; 2], dir: u8) -> PinDef {
        PinDef {
            number: "3".into(),
            name: "CLK".into(),
            ptype: PinType::Input,
            pos,
            len: 10.0,
            dir,
            show_number: true,
            show_name: true,
            part: 0,
        }
    }

    #[test]
    fn a_level_pin_is_numbered_above_its_line_and_a_vertical_one_turned_to_its_left() {
        let level = pin_number_place(&pin([0.0, 0.0], 0), 0);
        assert_eq!(
            level,
            TextPlace {
                at: [5.0, -1.0],
                align: TbAlign::Center,
                valign: TbVAlign::Bottom,
                turned: false
            }
        );
        // Pointing down: the line runs from (0,0) to (0,10); the number is left of it, turned a quarter counter-clockwise.
        let down = pin_number_place(&pin([0.0, 0.0], 1), 0);
        assert_eq!(
            down,
            TextPlace {
                at: [-1.0, 5.0],
                align: TbAlign::Center,
                valign: TbVAlign::Bottom,
                turned: true
            }
        );
    }

    #[test]
    fn a_turned_symbol_turns_the_number_with_its_pins() {
        // A pin pointing +x, the symbol turned a quarter: the pin points down on the page, so its number is turned.
        // The tip (10,0) turns to (0,10) and the body to (0,20): the middle is (0,15), the number left of it.
        let p = pin([10.0, 0.0], 0);
        let place = pin_number_place(&p, 1);
        assert!(place.turned);
        assert_eq!(place.at, [-1.0, 15.0]);
        // Turned two quarters the pin points left (level): its number is level, above the line.
        let flipped = pin_number_place(&p, 2);
        assert!(!flipped.turned);
    }

    #[test]
    fn the_text_angle_is_a_quarter_counter_clockwise_exactly_on_vertical_pins() {
        for dir in 0..4u8 {
            for rot in 0..4u8 {
                let a = pin_text_angle(dir, rot);
                let vertical = (dir + rot) % 2 == 1;
                assert_eq!(a != 0.0, vertical, "dir {dir} rot {rot}");
                if vertical {
                    assert!((a + std::f32::consts::FRAC_PI_2).abs() < 1e-6, "dir {dir} rot {rot}: {a}");
                }
                // The number and the name of a pin read the same way.
                let p = pin([0.0, 0.0], dir);
                assert_eq!(pin_number_place(&p, rot).turned, vertical);
                assert_eq!(pin_name_place(&p, rot).turned, vertical);
            }
        }
    }

    #[test]
    fn a_name_runs_into_the_body_from_the_body_end() {
        // Level, body to +x: the name starts 2 sub-units past the body end, left-aligned, level.
        let right = pin_name_place(&pin([0.0, 0.0], 0), 0);
        assert_eq!(
            (right.at, right.align, right.valign, right.turned),
            ([12.0, 0.0], TbAlign::Left, TbVAlign::Middle, false)
        );
        // Vertical, body up (-y): turned, running up from (0,-12), so it starts left-aligned.
        let up = pin_name_place(&pin([0.0, 0.0], 3), 0);
        assert!(up.turned);
        assert_eq!(up.at, [0.0, -12.0]);
        assert_eq!(up.align, TbAlign::Left);
        // Vertical, body down (+y): turned, running down, so right-aligned.
        let down = pin_name_place(&pin([0.0, 0.0], 1), 0);
        assert!(down.turned && down.align == TbAlign::Right);
    }

    #[test]
    fn a_text_box_hangs_from_its_anchor_and_turns_about_it() {
        // "ABCD" measured 14.4 x 7.2: top-left on the point, upright.
        let up = text_box([0.0, 0.0], [14.4, 7.2], TbAlign::Left, TbVAlign::Top, false);
        assert_eq!(up, [[0.0, 0.0], [14.4, 0.0], [14.4, 7.2], [0.0, 7.2]]);
        // Turned a quarter counter-clockwise: the box goes up and to the right of the point.
        let turned = text_box([0.0, 0.0], [14.4, 7.2], TbAlign::Left, TbVAlign::Top, true);
        assert!(turned.iter().all(|p| p[0] >= -1e-4 && p[0] <= 7.2 + 1e-4), "{turned:?}");
        assert!(turned.iter().all(|p| p[1] <= 1e-4 && p[1] >= -14.4 - 1e-4), "{turned:?}");
        // A centred anchor hangs the box equally on both sides of the point.
        let mid = text_box([0.0, 0.0], [10.0, 4.0], TbAlign::Center, TbVAlign::Middle, false);
        assert_eq!(mid[0], [-5.0, -2.0]);
        assert_eq!(mid[2], [5.0, 2.0]);
    }

    #[test]
    fn a_text_anchor_is_its_style_or_the_legacy_alignment() {
        assert_eq!(text_anchor(TextAlign::CenterBottom, None), (TbAlign::Center, TbVAlign::Bottom));
        assert_eq!(text_anchor(TextAlign::CenterCenter, None), (TbAlign::Center, TbVAlign::Middle));
        assert_eq!(text_anchor(TextAlign::LeftCenter, None), (TbAlign::Left, TbVAlign::Middle));
        let style = TextStyle {
            align: TbAlign::Right,
            valign: TbVAlign::Top,
            ..TextStyle::default()
        };
        assert_eq!(text_anchor(TextAlign::LeftCenter, Some(&style)), (TbAlign::Right, TbVAlign::Top));
        // The legacy value kept beside a style is the nearest one.
        assert_eq!(legacy_align(TbAlign::Left, TbVAlign::Top), TextAlign::LeftCenter);
        assert_eq!(legacy_align(TbAlign::Right, TbVAlign::Bottom), TextAlign::CenterBottom);
        assert_eq!(legacy_align(TbAlign::Center, TbVAlign::Middle), TextAlign::CenterCenter);
    }

    #[test]
    fn a_text_turn_is_written_only_when_turned_and_old_texts_read_upright() {
        let upright = SymGraphic::Text {
            pos: [1.0, 2.0],
            text: "T".into(),
            size: 6.0,
            align: TextAlign::LeftCenter,
            style: None,
            part: 0,
            rot: 0,
            upright: false,
        };
        let json = serde_json::to_string(&upright).unwrap();
        assert!(!json.contains("rot"), "an upright text is written as before: {json}");
        let turned = SymGraphic::Text {
            pos: [1.0, 2.0],
            text: "T".into(),
            size: 6.0,
            align: TextAlign::LeftCenter,
            style: None,
            part: 0,
            rot: 3,
            upright: false,
        };
        let json = serde_json::to_string(&turned).unwrap();
        assert!(json.contains("\"rot\":3"), "{json}");
        let back: SymGraphic = serde_json::from_str(&json).unwrap();
        assert_eq!(back, turned);
        // A text saved before the turn existed reads upright.
        let old: SymGraphic = serde_json::from_str(r#"{"Text":{"pos":[1.0,2.0],"text":"T","size":6.0,"align":"LeftCenter"}}"#).unwrap();
        assert!(matches!(old, SymGraphic::Text { rot: 0, .. }), "{old:?}");
    }

    #[test]
    fn the_upright_option_is_written_only_when_set_and_old_texts_read_without_it() {
        let plain = SymGraphic::Text {
            pos: [1.0, 2.0],
            text: "I".into(),
            size: 6.0,
            align: TextAlign::CenterCenter,
            style: None,
            part: 0,
            rot: 0,
            upright: false,
        };
        assert!(!serde_json::to_string(&plain).unwrap().contains("upright"), "a plain text is written as before");
        let kept = SymGraphic::Text {
            pos: [1.0, 2.0],
            text: "I".into(),
            size: 6.0,
            align: TextAlign::CenterCenter,
            style: None,
            part: 0,
            rot: 0,
            upright: true,
        };
        let json = serde_json::to_string(&kept).unwrap();
        assert!(json.contains("\"upright\":true"), "{json}");
        assert_eq!(serde_json::from_str::<SymGraphic>(&json).unwrap(), kept);
        let old: SymGraphic = serde_json::from_str(r#"{"Text":{"pos":[1.0,2.0],"text":"I","size":6.0,"align":"CenterCenter"}}"#).unwrap();
        assert_eq!(old, plain, "an older text is anchored at its point");
    }

    #[test]
    fn the_icon_look_is_written_only_when_set_and_round_trips() {
        let mut d = crate::model::builtin_symbol("Ground Port").unwrap();
        let json = serde_json::to_string(&d).unwrap();
        assert!(!json.contains("\"icon\""), "the default look is left out: {json}");
        d.icon = IconLook {
            texts: true,
            color: Some([1, 2, 3, 255]),
        };
        let json = serde_json::to_string(&d).unwrap();
        assert!(json.contains("\"icon\":{\"texts\":true,\"color\":[1,2,3,255]}"), "{json}");
        assert_eq!(serde_json::from_str::<SymbolDef>(&json).unwrap(), d);
        // Only the colour: the texts flag is left out and reads off.
        d.icon = IconLook {
            texts: false,
            color: Some([9, 9, 9, 255]),
        };
        let json = serde_json::to_string(&d).unwrap();
        assert!(!json.contains("texts"), "{json}");
        assert_eq!(serde_json::from_str::<SymbolDef>(&json).unwrap().icon, d.icon);
    }

    #[test]
    fn a_styled_text_round_trips_and_a_plain_one_writes_no_style() {
        let style = TextStyle {
            align: TbAlign::Right,
            valign: TbVAlign::Top,
            color: Some([200, 0, 0, 255]),
            size: None,
            font: "Mono".into(),
            bold: true,
            italic: false,
            line_align: TbAlign::Left,
        };
        let g = SymGraphic::Text {
            pos: [1.0, 2.0],
            text: "{value}".into(),
            size: 6.0,
            align: TextAlign::CenterCenter,
            style: Some(style),
            part: 0,
            rot: 0,
            upright: false,
        };
        let json = serde_json::to_string(&g).unwrap();
        assert!(json.contains("\"style\""), "{json}");
        let back: SymGraphic = serde_json::from_str(&json).unwrap();
        assert_eq!(back, g);
        let plain = SymGraphic::Text {
            pos: [1.0, 2.0],
            text: "T".into(),
            size: 6.0,
            align: TextAlign::LeftCenter,
            style: None,
            part: 0,
            rot: 0,
            upright: false,
        };
        let json = serde_json::to_string(&plain).unwrap();
        assert!(!json.contains("style"), "a plain text is written as before: {json}");
        // A text written before the style existed reads with none.
        let old: SymGraphic = serde_json::from_str(r#"{"Text":{"pos":[1.0,2.0],"text":"T","size":6.0,"align":"LeftCenter"}}"#).unwrap();
        assert_eq!(old, plain);
    }
}

#[cfg(test)]
mod text_part_tests {
    use super::*;

    #[test]
    fn a_text_keeps_its_part_through_a_save_and_an_old_text_is_common() {
        let t = SymGraphic::Text {
            pos: [1.0, 2.0],
            text: "T".into(),
            size: 6.0,
            align: TextAlign::LeftCenter,
            style: None,
            part: 2,
            rot: 0,
            upright: false,
        };
        assert_eq!(t.part(), 2);
        let json = serde_json::to_string(&t).unwrap();
        assert!(json.contains("\"part\":2"), "{json}");
        let back: SymGraphic = serde_json::from_str(&json).unwrap();
        assert_eq!(back, t);
        // a text saved before parts has no part: it is common to all parts, and is saved as before
        let old: SymGraphic = serde_json::from_str(r#"{"Text":{"pos":[1.0,2.0],"text":"T","size":6.0,"align":"LeftCenter"}}"#).unwrap();
        assert_eq!(old.part(), 0);
        let common = SymGraphic::Text {
            pos: [1.0, 2.0],
            text: "T".into(),
            size: 6.0,
            align: TextAlign::LeftCenter,
            style: None,
            part: 0,
            rot: 0,
            upright: false,
        };
        assert!(!serde_json::to_string(&common).unwrap().contains("part"));
    }

    /// A pin of a test symbol: number, name, electrical type and part.
    fn tpin(number: &str, name: &str, ptype: PinType, part: u8) -> PinDef {
        PinDef {
            number: number.into(),
            name: name.into(),
            ptype,
            pos: [0.0, 0.0],
            len: 2.0,
            dir: 2,
            show_number: true,
            show_name: true,
            part,
        }
    }

    /// A two-part symbol (an op-amp): part A has pins 1, 2, 3, part B pins 5, 6, 7, and pins 4 and 8 are common.
    fn two_part_op() -> SymbolDef {
        let pins = vec![
            tpin("1", "OUT", PinType::Output, 1),
            tpin("2", "IN-", PinType::Input, 1),
            tpin("3", "IN+", PinType::Input, 1),
            tpin("5", "OUT", PinType::Output, 2),
            tpin("6", "IN-", PinType::Input, 2),
            tpin("7", "IN+", PinType::Input, 2),
            tpin("4", "V-", PinType::Power, 0),
            tpin("8", "V+", PinType::Power, 0),
        ];
        SymbolDef {
            name: "OPAMP2".into(),
            description: String::new(),
            prefix: "U".into(),
            default_value: String::new(),
            power: None,
            parts: 2,
            bbox: [[0.0; 2]; 2],
            pins,
            graphics: vec![],
            part_offsets: vec![],
            alt0_name: String::new(),
            alternates: vec![],
            line_color: None,
            show_name_off: false,
            icon: Default::default(),
        }
    }

    /// `two_part_op` with a second alternative "Single" (one part) holding the same pins, edited by `f`.
    fn with_single_pins(f: impl FnOnce(&mut Vec<PinDef>)) -> SymbolDef {
        let mut def = two_part_op();
        let mut pins: Vec<PinDef> = def
            .pins
            .iter()
            .cloned()
            .map(|mut p| {
                p.part = 0;
                p
            })
            .collect();
        f(&mut pins);
        def.alternates.push(SymbolAlt {
            name: "Single".into(),
            parts: 1,
            pins,
            graphics: vec![],
            bbox: [[0.0; 2]; 2],
            part_offsets: vec![],
        });
        def
    }

    #[test]
    fn alternatives_with_the_same_pins_pass_the_check() {
        assert_eq!(pin_mismatch(&with_single_pins(|_| {})), None);
        assert_eq!(pin_mismatch(&two_part_op()), None, "one alternative: nothing to compare");
    }

    #[test]
    fn a_missing_pin_is_named_with_its_alternative() {
        let def = with_single_pins(|pins| pins.retain(|p| p.number != "6"));
        assert_eq!(pin_mismatch(&def).as_deref(), Some("Alternative 'Single' lacks pin 6"));
        let def = with_single_pins(|pins| pins.retain(|p| p.number != "6" && p.number != "7"));
        assert_eq!(pin_mismatch(&def).as_deref(), Some("Alternative 'Single' lacks pins 6, 7"));
    }

    #[test]
    fn an_extra_pin_is_named_in_number_order() {
        let def = with_single_pins(|pins| {
            pins.push(tpin("10", "X", PinType::Passive, 0));
            pins.push(tpin("9", "Y", PinType::Passive, 0));
        });
        assert_eq!(pin_mismatch(&def).as_deref(), Some("Alternative 'Single' has extra pins 9, 10"));
    }

    #[test]
    fn a_pin_named_differently_or_typed_differently_is_named() {
        let def = with_single_pins(|pins| pins.iter_mut().find(|p| p.number == "3").unwrap().name = "IN+".into());
        assert_eq!(pin_mismatch(&def), None, "the same name passes");
        let def = with_single_pins(|pins| pins.iter_mut().find(|p| p.number == "2").unwrap().name = "IN+".into());
        assert_eq!(pin_mismatch(&def).as_deref(), Some("pin 2 is named IN- in 'Alternative 1' and IN+ in 'Single'"));
        let def = with_single_pins(|pins| pins.iter_mut().find(|p| p.number == "1").unwrap().ptype = PinType::Input);
        assert_eq!(
            pin_mismatch(&def).as_deref(),
            Some("pin 1 is type Output in 'Alternative 1' and Input in 'Single'")
        );
    }

    #[test]
    fn every_alternative_is_compared_with_the_first() {
        let mut def = with_single_pins(|_| {});
        // A third alternative with only part A's pins.
        let a: Vec<PinDef> = def.pins.iter().filter(|p| p.part == 1).cloned().collect();
        def.alternates.push(SymbolAlt {
            name: "Part A only".into(),
            parts: 1,
            pins: a,
            graphics: vec![],
            bbox: [[0.0; 2]; 2],
            part_offsets: vec![],
        });
        assert_eq!(pin_mismatch(&def).as_deref(), Some("Alternative 'Part A only' lacks pins 4, 5, 6, 7, 8"));
    }

    #[test]
    fn a_common_pin_counts_once() {
        // Pin 4 is common: alternative 0 holds it once, so an alternative holding it once passes.
        let def = with_single_pins(|_| {});
        assert_eq!(def.pins.iter().filter(|p| p.number == "4").count(), 1);
        assert_eq!(pin_mismatch(&def), None);
        let def = with_single_pins(|pins| pins.retain(|p| p.number != "4"));
        assert_eq!(pin_mismatch(&def).as_deref(), Some("Alternative 'Single' lacks pin 4"));
    }

    #[test]
    fn an_older_symbol_with_a_single_drawing_reads_as_two_alternatives() {
        let old = r#"{"name":"OPAMP2","description":"","prefix":"U","default_value":"","power":null,"parts":2,"bbox":[[0,0],[1,1]],
            "pins":[{"number":"1","name":"A","ptype":"Input","pos":[0,0],"len":2,"dir":2,"show_number":true,"show_name":true,"part":1}],
            "graphics":[],
            "single":{"pins":[{"number":"1","name":"A","ptype":"Input","pos":[0,0],"len":2,"dir":2,"show_number":true,"show_name":true,"part":0}],"graphics":[],"bbox":[[0,0],[3,3]]}}"#;
        let d: SymbolDef = serde_json::from_str(old).unwrap();
        assert_eq!(d.alt_count(), 2, "alternative 0 and the Single drawing");
        assert_eq!(d.alt_name(1), "Single");
        assert_eq!(d.alternates[0].parts, 1);
        assert_eq!(d.alternates[0].bbox, [[0.0, 0.0], [3.0, 3.0]]);
        assert_eq!(d.alt_name(0), "Alternative 1");
        let text = serde_json::to_string(&d).unwrap();
        assert!(!text.contains("single"), "the single drawing is not written any more: {text}");
        let back: SymbolDef = serde_json::from_str(&text).unwrap();
        assert_eq!(back, d);
    }

    #[test]
    fn an_older_symbol_without_alternatives_reads_as_one() {
        let old = r#"{"name":"R","description":"","prefix":"R","default_value":"","power":null,"parts":1,"bbox":[[0,0],[1,1]],"pins":[],"graphics":[]}"#;
        let d: SymbolDef = serde_json::from_str(old).unwrap();
        assert_eq!(d.alt_count(), 1);
        assert!(d.alternates.is_empty());
        assert!(!serde_json::to_string(&d).unwrap().contains("alternates"), "nothing extra written");
        assert!(matches!(d.alt_def(0), std::borrow::Cow::Borrowed(_)));
    }

    #[test]
    fn alternatives_round_trip_with_their_names_and_parts() {
        let mut def = with_single_pins(|_| {});
        def.alt0_name = "Quad".into();
        let back: SymbolDef = serde_json::from_str(&serde_json::to_string(&def).unwrap()).unwrap();
        assert_eq!(back, def);
        assert_eq!(back.alt_name(0), "Quad");
        assert_eq!(back.alt_name(1), "Single");
    }

    #[test]
    fn add_copy_and_empty_alternatives() {
        let mut def = two_part_op();
        let copy = def.add_alt(Some(0));
        assert_eq!(copy, 1);
        assert_eq!(def.alt_def(1).parts, 2, "a copy keeps the parts");
        assert_eq!(def.alt_def(1).pins, def.alt_def(0).pins);
        assert_eq!(def.alt_name(1), "Alternative 1 (copy)");
        let empty = def.add_alt(None);
        assert_eq!(empty, 2);
        assert_eq!(def.alt_def(2).parts, 1);
        assert!(def.alt_def(2).pins.is_empty());
        assert_eq!(def.alt_name(2), "Alternative 3");
    }

    #[test]
    fn delete_keeps_one_alternative_and_promotes_the_next() {
        let mut def = with_single_pins(|_| {});
        assert!(def.delete_alt(0).is_ok());
        assert_eq!(def.alt_count(), 1);
        assert_eq!(def.alt_name(0), "Single", "the first of the others becomes alternative 0");
        assert_eq!(def.parts, 1);
        assert!(def.delete_alt(0).is_err(), "the last alternative stays");
        assert_eq!(def.alt_count(), 1);
    }

    #[test]
    fn set_alt_writes_one_alternative_back() {
        let mut def = with_single_pins(|_| {});
        def.rename_alt(1, "Gate");
        let mut work = def.alt_def(1).into_owned();
        work.pins.retain(|p| p.number != "8");
        def.set_alt(1, &work);
        assert_eq!(def.alt_name(1), "Gate", "the name stays");
        assert_eq!(def.alt_def(1).pins.len(), 7);
        assert_eq!(def.alt_def(0).pins.len(), 8, "the other alternatives are as they were");
    }

    #[test]
    fn view_is_the_part_of_the_chosen_alternative() {
        let def = with_single_pins(|_| {});
        assert_eq!(def.view(0, 1).pins.len(), 5, "part A: its pins and the common ones");
        assert_eq!(def.view(1, 0).pins.len(), 8, "the one-part alternative: all of it");
        assert_eq!(def.view(9, 1).pins.len(), 5, "an alternative that does not exist: alternative 0");
    }

    #[test]
    fn the_single_view_of_a_multi_part_alternative_holds_every_part() {
        let def = two_part_op();
        let s = def.view(0, 0).into_owned();
        assert_eq!(s.parts_count(), 1);
        assert!(s.pins.iter().all(|p| p.part == 0));
        assert_eq!(s.pins.len(), 8, "every part together, the common pins once");
    }
}

#[cfg(test)]
mod turn_ccw_tests {
    use super::*;

    #[test]
    fn one_space_turns_a_pin_pointing_right_up_on_the_screen() {
        // Screen y points down, so up is [0, -1]: right goes to up, up goes to left, four presses come back.
        assert_eq!(turn_vec([1.0, 0.0], turn_ccw_rot(0)), [0.0, -1.0]);
        assert_eq!(turn_vec([0.0, -1.0], turn_ccw_rot(0)), [-1.0, 0.0]);
        let mut r = 0u8;
        for _ in 0..4 {
            r = turn_ccw_rot(r);
        }
        assert_eq!(r, 0);
        // A counter-clockwise step is the stored count minus one (the stored count runs clockwise).
        assert_eq!(turn_ccw_rot(0), 3);
    }
}

#[cfg(test)]
mod shape_tests {
    use super::*;

    #[test]
    fn an_old_rectangle_without_a_radius_loads_with_square_corners_and_saves_without_one() {
        let old: SymGraphic = serde_json::from_str(r#"{"Rect":{"min":[0.0,0.0],"max":[10.0,5.0],"filled":true}}"#).unwrap();
        assert!(matches!(old, SymGraphic::Rect { r, .. } if r == 0.0));
        assert!(old.curve_outline().is_none(), "square corners are drawn as before");
        let text = serde_json::to_string(&old).unwrap();
        assert!(!text.contains("\"r\""), "{text}");
        let round = SymGraphic::Rect {
            min: [0.0, 0.0],
            max: [10.0, 5.0],
            filled: false,
            r: 2.0,
            style: SymStyle {
                width: Some(0.2),
                ..SymStyle::default()
            },
        };
        let back: SymGraphic = serde_json::from_str(&serde_json::to_string(&round).unwrap()).unwrap();
        assert_eq!(back, round);
    }

    #[test]
    fn the_new_shapes_round_trip_and_old_files_still_load() {
        let shapes = [
            SymGraphic::Ellipse {
                c: [1.0, 2.0],
                r: [3.0, 4.0],
                filled: true,
                style: SymStyle {
                    fill: Some(FillMode::Body),
                    part: 2,
                    ..SymStyle::default()
                },
            },
            SymGraphic::EllArc {
                c: [1.0, 2.0],
                r: [3.0, 4.0],
                start_deg: 10.0,
                end_deg: 200.0,
                style: SymStyle::default(),
            },
            SymGraphic::Bezier {
                pts: vec![[0.0, 0.0], [1.0, 2.0], [3.0, 2.0], [4.0, 0.0]],
                style: SymStyle {
                    line_color: Some([1, 2, 3, 4]),
                    ..SymStyle::default()
                },
            },
        ];
        for g in shapes {
            let back: SymGraphic = serde_json::from_str(&serde_json::to_string(&g).unwrap()).unwrap();
            assert_eq!(back, g);
        }
        // A symbol saved before these shapes existed reads the same.
        let def = builtin_symbol("Resistor").unwrap();
        let back: SymbolDef = serde_json::from_str(&serde_json::to_string(&def).unwrap()).unwrap();
        assert_eq!(back, def);
    }

    #[test]
    fn the_curves_use_the_schematic_geometry() {
        let e = SymGraphic::Ellipse {
            c: [0.0, 0.0],
            r: [20.0, 10.0],
            filled: false,
            style: SymStyle::default(),
        };
        let (pts, closed) = e.curve_outline().unwrap();
        assert!(closed && pts.iter().all(|p| ((p[0] / 20.0).powi(2) + (p[1] / 10.0).powi(2) - 1.0).abs() < 1e-3));
        assert_ne!(pts.first(), pts.last(), "a closed outline does not repeat its start");
        let b = SymGraphic::Bezier {
            pts: vec![[0.0, 0.0], [10.0, 30.0], [20.0, 30.0], [30.0, 0.0]],
            style: SymStyle::default(),
        };
        let (s, closed) = b.curve_outline().unwrap();
        assert!(!closed && s[0] == [0.0, 0.0] && *s.last().unwrap() == [30.0, 0.0]);
        let r = SymGraphic::Rect {
            min: [0.0, 0.0],
            max: [40.0, 20.0],
            filled: false,
            r: 5.0,
            style: SymStyle::default(),
        };
        let (rr, closed) = r.curve_outline().unwrap();
        assert!(closed && rr.iter().all(|p| p[0] >= -1e-3 && p[0] <= 40.001 && p[1] >= -1e-3 && p[1] <= 20.001));
        assert!(!rr.iter().any(|p| p[0].abs() < 1e-3 && p[1].abs() < 1e-3), "the square corner is cut");
        // The box of a shape is its curve's, for the bounding box and the icon.
        assert_eq!(graphic_points(&e).len(), 2);
        let mut moved = b.clone();
        shift_graphic(&mut moved, [1.0, 1.0]);
        assert!(matches!(moved, SymGraphic::Bezier { pts, .. } if pts[3] == [31.0, 1.0]));
    }
}
