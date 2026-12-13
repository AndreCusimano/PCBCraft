//! Footprint definitions: pads, graphics, courtyard, drilled holes and 3D bodies, stored as data.
//! The built-in set reproduces the footprints PCBCraft has always drawn (`builtin_footprints`).
//! A board keeps a copy of every definition its footprints use (`Pcb::fp_defs`).

use super::{Footprint, Layer, Pcb, TextStyle, MAX_MECHANICAL_LAYERS};
use crate::units::{Nm, Pt};
use serde::{Deserialize, Serialize};

/// Copper shape of a pad. `Rect` takes the pad's `corner_radius`; `Slot` is a stadium (obround) whose
/// ends are half the short side; `Custom` is the outline drawn in `PadDef::custom`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "PadShapeIn")]
pub enum PadShape {
    Rect,
    Round,
    Slot,
    Custom,
}

/// Shapes as they can appear in saved files: the four current ones, plus the two that were removed
/// (`Oval` is now `Slot`; `RoundRect` is a `Rect` with a corner radius). The migrations rewrite them with
/// their radius; this reader only keeps old files from failing to load.
#[derive(Deserialize)]
enum PadShapeIn {
    Rect,
    Round,
    Slot,
    Custom,
    Oval,
    RoundRect {
        // Serialized shape: saved libraries carry this value even though the editor does not read it.
        #[allow(dead_code)]
        ratio_pct: u8,
    },
}

impl From<PadShapeIn> for PadShape {
    fn from(s: PadShapeIn) -> PadShape {
        match s {
            PadShapeIn::Rect | PadShapeIn::RoundRect { .. } => PadShape::Rect,
            PadShapeIn::Round => PadShape::Round,
            PadShapeIn::Slot | PadShapeIn::Oval => PadShape::Slot,
            PadShapeIn::Custom => PadShape::Custom,
        }
    }
}

/// Which copper a pad is on. `Through` pads are drilled and sit on every copper layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PadLayers {
    Top,
    Bottom,
    Through,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PadDef {
    pub number: String,
    /// Centre of the pad, relative to the footprint origin.
    pub pos: Pt,
    pub size: [Nm; 2],
    pub shape: PadShape,
    /// Corner radius of a `Rect` or `Custom` outline (every convex and concave corner of the perimeter).
    /// Zero = sharp corners. Not used by `Round` and `Slot`.
    #[serde(default)]
    pub corner_radius: Nm,
    /// Drill diameter; zero for surface-mount pads.
    pub hole: Nm,
    pub layers: PadLayers,
    pub rot_deg: f32,
    pub paste: bool,
    pub mask_expansion: Nm,
    /// Paste opening expansion (negative shrinks); None = from the rules.
    #[serde(default)]
    pub paste_expansion: Option<Nm>,
    /// Different shape/size on inner and bottom copper (top uses `shape`/`size`); None = same everywhere.
    #[serde(default)]
    pub stack: Option<PadStack>,
    /// Custom pad outline (pad-relative, unrotated); non-empty overrides `shape`/`size` for copper.
    #[serde(default)]
    pub custom: Vec<Pt>,
    /// Slot length for oval/slotted holes (0 = round hole of `hole`).
    #[serde(default)]
    pub slot: Nm,
    /// Solder mask: an exposed pad has an opening (grown by `mask_expansion`), a tented pad has none.
    #[serde(default)]
    pub mask: PadMask,
    /// The point of the pad's box that its X/Y position names (the centre is stored; see `anchor_point`).
    #[serde(default)]
    pub anchor: Anchor,
    /// Turn of a slotted hole relative to the pad (added to `rot_deg`); the slot runs along the turned x axis.
    #[serde(default)]
    pub hole_rot_deg: f32,
}

/// Solder mask of a pad. `Exposed` leaves an opening of the pad in the mask, `Tented` covers the pad.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PadMask {
    #[default]
    Exposed,
    Tented,
}

/// The point of a pad's box that is its position: one of the nine points of a 3 x 3 grid. `Centre` is the
/// stored centre of the pad itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Anchor {
    TopLeft,
    TopCentre,
    TopRight,
    CentreLeft,
    #[default]
    Centre,
    CentreRight,
    BottomLeft,
    BottomCentre,
    BottomRight,
}

impl Anchor {
    /// All nine anchors, row by row from the top.
    pub const ALL: [Anchor; 9] = [
        Anchor::TopLeft,
        Anchor::TopCentre,
        Anchor::TopRight,
        Anchor::CentreLeft,
        Anchor::Centre,
        Anchor::CentreRight,
        Anchor::BottomLeft,
        Anchor::BottomCentre,
        Anchor::BottomRight,
    ];

    /// Position of the anchor in the pad's box, each axis -1 (left or top), 0 (middle) or 1 (right or bottom).
    /// The footprint's y axis points down, so the top row has y = -1.
    pub fn unit(self) -> [f64; 2] {
        match self {
            Anchor::TopLeft => [-1.0, -1.0],
            Anchor::TopCentre => [0.0, -1.0],
            Anchor::TopRight => [1.0, -1.0],
            Anchor::CentreLeft => [-1.0, 0.0],
            Anchor::Centre => [0.0, 0.0],
            Anchor::CentreRight => [1.0, 0.0],
            Anchor::BottomLeft => [-1.0, 1.0],
            Anchor::BottomCentre => [0.0, 1.0],
            Anchor::BottomRight => [1.0, 1.0],
        }
    }

    /// The anchor at grid cell (column, row), both 0 to 2.
    pub fn from_cell(col: usize, row: usize) -> Anchor {
        Anchor::ALL[row.min(2) * 3 + col.min(2)]
    }
}

/// Pad shapes per copper position for a full pad stack.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PadStack {
    pub inner: (PadShape, [Nm; 2]),
    pub bottom: (PadShape, [Nm; 2]),
    /// Remove unconnected inner-layer annular rings.
    #[serde(default)]
    pub remove_unused_inner: bool,
}

impl Default for PadDef {
    fn default() -> Self {
        PadDef {
            number: String::new(),
            pos: [Nm::ZERO; 2],
            size: [Nm::from_mm(1.0); 2],
            shape: PadShape::Rect,
            corner_radius: Nm::ZERO,
            hole: Nm::ZERO,
            layers: PadLayers::Top,
            rot_deg: 0.0,
            paste: true,
            mask_expansion: Nm::ZERO,
            paste_expansion: None,
            stack: None,
            custom: vec![],
            slot: Nm::ZERO,
            mask: PadMask::Exposed,
            anchor: Anchor::Centre,
            hole_rot_deg: 0.0,
        }
    }
}

impl PadDef {
    /// The corner radius as KiCad's `roundrect_rratio`: a fraction of the shorter side, 0 to 0.5.
    pub fn corner_ratio(&self) -> f64 {
        let short = self.size[0].0.min(self.size[1].0) as f64;
        if short <= 0.0 {
            return 0.0;
        }
        (self.corner_radius.0 as f64 / short).clamp(0.0, 0.5)
    }

    /// The anchor point of the pad in footprint coordinates: the centre moved by the anchor's offset in the pad's
    /// box, turned with the pad. For the centre anchor this is `pos`.
    pub fn anchor_point(&self) -> Pt {
        let u = self.anchor.unit();
        let (hw, hh) = (self.size[0].0 as f64 / 2.0, self.size[1].0 as f64 / 2.0);
        let (x, y) = (u[0] * hw, u[1] * hh);
        let (s, c) = (self.rot_deg as f64).to_radians().sin_cos();
        let (dx, dy) = (x * c - y * s, x * s + y * c);
        [Nm((self.pos[0].0 as f64 + dx).round() as i64), Nm((self.pos[1].0 as f64 + dy).round() as i64)]
    }

    /// Moves the pad so that its anchor point is at `at`. The pad's shape and size stay as they are.
    pub fn set_anchor_point(&mut self, at: Pt) {
        let now = self.anchor_point();
        self.pos = [Nm(self.pos[0].0 + at[0].0 - now[0].0), Nm(self.pos[1].0 + at[1].0 - now[1].0)];
    }
}

/// A 3D model file attached to a footprint (STEP, WRL, STL, OBJ), placed relative to the
/// footprint origin: offset in nm (x, y, z above the board surface) and rotation in degrees.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelRef {
    pub path: String,
    pub offset: [Nm; 3],
    pub rot_deg: [f32; 3],
    #[serde(default = "one_f32")]
    pub scale: f32,
}

fn one_f32() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FpGraphic {
    Line {
        layer: Layer,
        a: Pt,
        b: Pt,
        width: Nm,
    },
    Circle {
        layer: Layer,
        c: Pt,
        r: Nm,
        width: Nm,
    },
    Arc {
        layer: Layer,
        c: Pt,
        r: Nm,
        start_deg: f32,
        end_deg: f32,
        width: Nm,
    },
    /// A rectangle with opposite corners `a` and `b`; its outline stroke is `width`. `r` is the radius of its corners
    /// (0: square corners, rounded only like the line joins, radius = half the width; older files have none).
    Rect {
        layer: Layer,
        a: Pt,
        b: Pt,
        width: Nm,
        #[serde(default, skip_serializing_if = "is_zero_nm")]
        r: Nm,
    },
}

fn is_zero_nm(v: &Nm) -> bool {
    v.0 == 0
}

impl FpGraphic {
    /// The layer the graphic is drawn on.
    pub fn layer(&self) -> Layer {
        match self {
            FpGraphic::Line { layer, .. } | FpGraphic::Circle { layer, .. } | FpGraphic::Arc { layer, .. } | FpGraphic::Rect { layer, .. } => *layer,
        }
    }

    /// The graphic as lines, circles and arcs: a rectangle becomes its four sides (same layer and width), and a
    /// rectangle with round corners its four sides and four quarter arcs (the radius limited to half the shorter
    /// side); the other graphics are returned as they are. Code that only knows lines, circles and arcs works on
    /// these.
    pub fn primitives(&self) -> Vec<FpGraphic> {
        match self {
            FpGraphic::Rect { layer, a, b, width, r } => {
                let (x0, x1) = (a[0].min(b[0]), a[0].max(b[0]));
                let (y0, y1) = (a[1].min(b[1]), a[1].max(b[1]));
                let r = Nm(r.0.clamp(0, (x1.0 - x0.0).min(y1.0 - y0.0) / 2));
                if r.0 == 0 {
                    let p: [Pt; 4] = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
                    return (0..4)
                        .map(|k| FpGraphic::Line {
                            layer: *layer,
                            a: p[k],
                            b: p[(k + 1) % 4],
                            width: *width,
                        })
                        .collect();
                }
                let (layer, width) = (*layer, *width);
                let (xi0, xi1, yi0, yi1) = (Nm(x0.0 + r.0), Nm(x1.0 - r.0), Nm(y0.0 + r.0), Nm(y1.0 - r.0));
                let line = |a: Pt, b: Pt| FpGraphic::Line { layer, a, b, width };
                // Each corner: its arc's centre and the angle it starts at (a quarter turn on from there), as
                // `sheet_objects::round_rect_points` takes them; the sides join the arcs' ends.
                let arc = |c: Pt, s: f32| FpGraphic::Arc {
                    layer,
                    c,
                    r,
                    start_deg: s,
                    end_deg: s + 90.0,
                    width,
                };
                let mut out = vec![arc([xi0, yi0], 180.0), arc([xi1, yi0], 270.0), arc([xi1, yi1], 0.0), arc([xi0, yi1], 90.0)];
                if xi0 != xi1 {
                    out.push(line([xi0, y0], [xi1, y0]));
                    out.push(line([xi1, y1], [xi0, y1]));
                }
                if yi0 != yi1 {
                    out.push(line([x1, yi0], [x1, yi1]));
                    out.push(line([x0, yi1], [x0, yi0]));
                }
                out
            }
            other => vec![other.clone()],
        }
    }
}

/// Every graphic of `gs` as lines, circles and arcs (rectangles expanded, see `FpGraphic::primitives`).
pub fn primitive_graphics(gs: &[FpGraphic]) -> Vec<FpGraphic> {
    gs.iter().flat_map(|g| g.primitives()).collect()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum BodyKind {
    Box,
    Cylinder,
    Sphere,
    /// Outline in footprint coordinates relative to `offset`.
    Extruded(Vec<Pt>),
}

/// One 3D body of a footprint. `offset` is the centre; `size` the width and depth (`Box`, `Cylinder`
/// and `Sphere` use `size[0]` as the diameter of round shapes).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Body3d {
    pub kind: BodyKind,
    pub offset: Pt,
    pub size: [Nm; 2],
    pub height: Nm,
    pub standoff: Nm,
    pub color: [u8; 3],
    /// 255 = opaque.
    pub alpha: u8,
}

/// A text of a footprint, placed relative to the footprint origin on `layer`. The text is what the
/// user typed; `.Designator` and `.Value` in it are replaced by the designator and the value of the
/// placed footprint (see `expand_placeholders`). A text whose whole content is `.Designator` is the
/// designator of the footprint: its position and look are the default of the board's designator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FpText {
    pub layer: Layer,
    /// Anchor point, relative to the footprint origin.
    pub pos: Pt,
    pub text: String,
    /// Height of the characters.
    pub height: Nm,
    /// Turn in degrees, counter-clockwise on the screen (added to the footprint's own turn on the board).
    #[serde(default)]
    pub rot_deg: f32,
    /// 3 x 3 anchor, colour, font and style; None = centred on the point, the layer colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<TextStyle>,
}

/// What a footprint text stands for on a placed footprint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FpTextKind {
    /// Plain text.
    Free,
    /// The designator of the placed footprint (the whole text is `.Designator`).
    Designator,
    /// The value (comment) of the placed footprint (the whole text is `.Value`).
    Value,
}

impl FpText {
    /// The kind of the text, from its content: `.Designator` and `.Value` alone make the designator and the value.
    pub fn kind(&self) -> FpTextKind {
        match self.text.trim() {
            DESIGNATOR_TOKEN => FpTextKind::Designator,
            VALUE_TOKEN => FpTextKind::Value,
            _ => FpTextKind::Free,
        }
    }
}

/// The placeholder of the designator in a footprint text.
pub const DESIGNATOR_TOKEN: &str = ".Designator";
/// The placeholder of the value in a footprint text.
pub const VALUE_TOKEN: &str = ".Value";

/// `text` with `.Designator` and `.Value` replaced by `designator` and `value`.
pub fn expand_placeholders(text: &str, designator: &str, value: &str) -> String {
    text.replace(DESIGNATOR_TOKEN, designator).replace(VALUE_TOKEN, value)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FootprintDef {
    pub name: String,
    pub description: String,
    pub prefix: String,
    pub pads: Vec<PadDef>,
    pub graphics: Vec<FpGraphic>,
    /// Bounding box (min, max) used for selection, overlap checks and the board outline check.
    pub courtyard: [Pt; 2],
    /// The courtyard was estimated from pads and graphics (KiCad import, no F.CrtYd/B.CrtYd in the file).
    /// The ComponentClearance check skips such footprints, as KiCad's DRC does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub courtyard_estimated: bool,
    /// Non-plated holes: centre and diameter.
    pub npth: Vec<(Pt, Nm)>,
    pub bodies: Vec<Body3d>,
    pub show_designator: bool,
    /// Net-tie groups: pads of the same group may join different nets (pad numbers).
    #[serde(default)]
    pub net_ties: Vec<Vec<String>>,
    /// 3D model files (in addition to or instead of `bodies`).
    #[serde(default)]
    pub models: Vec<ModelRef>,
    /// Texts on the footprint's layers (silkscreen, assembly, ...), placeholders included.
    #[serde(default)]
    pub texts: Vec<FpText>,
    /// The layers beyond the standard set, and the names given to layers (the Layers pane).
    #[serde(default)]
    pub layers: FpLayers,
}

impl Default for FootprintDef {
    fn default() -> Self {
        FootprintDef {
            name: String::new(),
            description: String::new(),
            prefix: String::new(),
            pads: vec![],
            graphics: vec![],
            courtyard: [[Nm::ZERO; 2]; 2],
            courtyard_estimated: false,
            npth: vec![],
            bodies: vec![],
            show_designator: true,
            net_ties: vec![],
            models: vec![],
            texts: vec![],
            layers: FpLayers::default(),
        }
    }
}

/// The layers of a footprint beyond the standard ones: the Mechanical layers it adds, and the names given to layers.
/// Kept with the footprint, so they are saved with its library.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FpLayers {
    /// Layers the footprint adds to the standard set (Mechanical layers, shown after them).
    #[serde(default)]
    pub added: Vec<Layer>,
    /// Display names of layers renamed in the footprint; a layer without one shows its own name.
    #[serde(default)]
    pub names: Vec<(Layer, String)>,
}

/// The layers every footprint has, in the order of the layer bar and of the Layers pane. Only their names can be
/// changed, not the layers themselves.
pub const STANDARD_FP_LAYERS: [Layer; 18] = [
    Layer::Top,
    Layer::Bottom,
    Layer::TopPaste,
    Layer::BottomPaste,
    Layer::TopOverlay,
    Layer::BottomOverlay,
    Layer::CourtyardTop,
    Layer::CourtyardBottom,
    Layer::AssemblyTop,
    Layer::AssemblyBottom,
    Layer::RouteToolPath,
    Layer::BoardCutout,
    Layer::KeepOut,
    Layer::TopSolder,
    Layer::BottomSolder,
    Layer::Mechanical(1),
    Layer::Mechanical(13),
    Layer::MultiLayer,
];

/// Longest name of a layer, in characters.
pub const MAX_LAYER_NAME: usize = 40;

impl FootprintDef {
    /// Every layer of the footprint: the standard ones, then the added ones.
    pub fn layer_list(&self) -> Vec<Layer> {
        STANDARD_FP_LAYERS.iter().copied().chain(self.layers.added.iter().copied()).collect()
    }

    /// The name shown for `l`: the name given in this footprint, else the layer's own name.
    pub fn layer_name(&self, l: Layer) -> String {
        self.layers
            .names
            .iter()
            .find(|(x, _)| *x == l)
            .map(|(_, n)| n.clone())
            .unwrap_or_else(|| l.name())
    }

    /// Gives layer `l` the name `name` (trimmed, at most `MAX_LAYER_NAME` characters); an empty name, or the layer's
    /// own name, takes the name away. Returns false when `l` is not a layer of the footprint or the name is empty.
    pub fn rename_layer(&mut self, l: Layer, name: &str) -> bool {
        if !self.layer_list().contains(&l) {
            return false;
        }
        let name: String = name.trim().chars().take(MAX_LAYER_NAME).collect();
        self.layers.names.retain(|(x, _)| *x != l);
        if !name.is_empty() && name != l.name() {
            self.layers.names.push((l, name));
        }
        true
    }

    /// Adds a Mechanical layer with the lowest free number and returns it; None when all are in use.
    pub fn add_layer(&mut self) -> Option<Layer> {
        let used = self.layer_list();
        let n = (1..=MAX_MECHANICAL_LAYERS).find(|n| !used.contains(&Layer::Mechanical(*n)))?;
        self.layers.added.push(Layer::Mechanical(n));
        Some(Layer::Mechanical(n))
    }
}

impl FootprintDef {
    /// The courtyard box in footprint millimetres (opposite corners): the bounds of what is drawn on the courtyard
    /// layers (top and bottom), so an edited or deleted outline is what placement, DRC, the spatial index and the 3D
    /// view use. A definition with no courtyard drawing keeps its stored box (`courtyard`). Computed on demand, so
    /// no edit path has to keep the stored box in step.
    pub fn courtyard_box(&self) -> [Pt; 2] {
        let mut lo: Option<[Nm; 2]> = None;
        let mut hi: Option<[Nm; 2]> = None;
        let mut take = |p: Pt| {
            lo = Some(lo.map_or(p, |l| [l[0].min(p[0]), l[1].min(p[1])]));
            hi = Some(hi.map_or(p, |h| [h[0].max(p[0]), h[1].max(p[1])]));
        };
        for g in &self.graphics {
            if !matches!(g.layer(), Layer::CourtyardTop | Layer::CourtyardBottom) {
                continue;
            }
            match g {
                FpGraphic::Line { a, b, .. } | FpGraphic::Rect { a, b, .. } => {
                    take(*a);
                    take(*b);
                }
                FpGraphic::Circle { c, r, .. } | FpGraphic::Arc { c, r, .. } => {
                    take([c[0] - *r, c[1] - *r]);
                    take([c[0] + *r, c[1] + *r]);
                }
            }
        }
        match (lo, hi) {
            (Some(a), Some(b)) => [a, b],
            _ => self.courtyard,
        }
    }

    /// The text that is the designator of the footprint (`.Designator` alone), if the definition has one.
    pub fn designator_text(&self) -> Option<&FpText> {
        self.texts.iter().find(|t| t.kind() == FpTextKind::Designator)
    }
}

// ---------------------------------------------------------------- built-in definitions

const SILK_WIDTH: f64 = 0.2;

fn p(x: f64, y: f64) -> Pt {
    [Nm::from_mm(x), Nm::from_mm(y)]
}

fn smd(number: &str, pos: Pt, w: f64, h: f64) -> PadDef {
    PadDef {
        number: number.into(),
        pos,
        size: [Nm::from_mm(w), Nm::from_mm(h)],
        shape: PadShape::Rect,
        hole: Nm::ZERO,
        layers: PadLayers::Top,
        rot_deg: 0.0,
        paste: true,
        mask_expansion: Nm::ZERO,
        ..Default::default()
    }
}

/// Drilled pad. `square` pads are rectangles (pin 1 of a row), the others round.
fn tht(number: &str, pos: Pt, d: f64, hole: f64, square: bool) -> PadDef {
    PadDef {
        number: number.into(),
        pos,
        size: [Nm::from_mm(d), Nm::from_mm(d)],
        shape: if square { PadShape::Rect } else { PadShape::Round },
        hole: Nm::from_mm(hole),
        layers: PadLayers::Through,
        rot_deg: 0.0,
        paste: false,
        mask_expansion: Nm::ZERO,
        ..Default::default()
    }
}

fn silk_line(a: Pt, b: Pt) -> FpGraphic {
    FpGraphic::Line {
        layer: Layer::TopOverlay,
        a,
        b,
        width: Nm::from_mm(SILK_WIDTH),
    }
}

/// The four sides of a rectangle, in the order they are drawn.
fn silk_rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<FpGraphic> {
    vec![
        silk_line(p(x0, y0), p(x1, y0)),
        silk_line(p(x1, y0), p(x1, y1)),
        silk_line(p(x1, y1), p(x0, y1)),
        silk_line(p(x0, y1), p(x0, y0)),
    ]
}

fn bx(offset: Pt, w: f64, h: f64, color: [u8; 3], height: f64) -> Body3d {
    Body3d {
        kind: BodyKind::Box,
        offset,
        size: [Nm::from_mm(w), Nm::from_mm(h)],
        height: Nm::from_mm(height),
        standoff: Nm::ZERO,
        color,
        alpha: 255,
    }
}

fn round(offset: Pt, d: f64, color: [u8; 3], height: f64) -> Body3d {
    Body3d {
        kind: BodyKind::Cylinder,
        offset,
        size: [Nm::from_mm(d), Nm::from_mm(d)],
        height: Nm::from_mm(height),
        standoff: Nm::ZERO,
        color,
        alpha: 255,
    }
}

fn def(name: &str, description: &str, prefix: &str) -> FootprintDef {
    FootprintDef {
        name: name.into(),
        description: description.into(),
        prefix: prefix.into(),
        pads: vec![],
        graphics: vec![],
        courtyard: [p(0.0, 0.0), p(0.0, 0.0)],
        npth: vec![],
        bodies: vec![],
        show_designator: true,
        ..Default::default()
    }
}

const GOLD: [u8; 3] = [0xd8, 0xb0, 0x4a];

fn res_0603() -> FootprintDef {
    FootprintDef {
        pads: vec![smd("1", p(-0.8, 0.0), 0.9, 0.95), smd("2", p(0.8, 0.0), 0.9, 0.95)],
        graphics: vec![silk_line(p(-1.5, -0.85), p(1.5, -0.85)), silk_line(p(-1.5, 0.85), p(1.5, 0.85))],
        courtyard: [p(-1.6, -0.95), p(1.6, 0.95)],
        bodies: vec![bx(p(0.0, 0.0), 1.1, 0.84, [0x1e, 0x1e, 0x1e], 0.45)],
        ..def("RES-0603", "Chip resistor 0603", "R")
    }
}

fn cap_0603() -> FootprintDef {
    FootprintDef {
        pads: vec![smd("1", p(-0.8, 0.0), 0.9, 0.95), smd("2", p(0.8, 0.0), 0.9, 0.95)],
        graphics: vec![silk_line(p(-1.5, -0.85), p(1.5, -0.85)), silk_line(p(-1.5, 0.85), p(1.5, 0.85))],
        courtyard: [p(-1.6, -0.95), p(1.6, 0.95)],
        bodies: vec![bx(p(0.0, 0.0), 1.2, 0.84, [0xb0, 0x86, 0x52], 0.6)],
        ..def("CAP-0603", "Chip capacitor 0603", "C")
    }
}

fn led_0805() -> FootprintDef {
    let mut graphics = silk_rect(-1.9, -1.0, 1.9, 1.0);
    graphics.push(silk_line(p(-2.2, -1.0), p(-2.2, 1.0)));
    FootprintDef {
        pads: vec![smd("1", p(-1.0, 0.0), 1.0, 1.3), smd("2", p(1.0, 0.0), 1.0, 1.3)],
        graphics,
        courtyard: [p(-2.3, -1.1), p(2.0, 1.1)],
        bodies: vec![
            bx(p(0.0, 0.0), 1.5, 1.24, [0xee, 0xee, 0xe2], 0.8),
            bx(p(0.0, 0.0), 0.7, 0.7, [0xf0, 0xd8, 0x60], 0.8),
        ],
        ..def("LED-0805", "LED 0805", "D")
    }
}

fn dip_8() -> FootprintDef {
    // Pins 1-4 run down the left side, pins 5-8 back up the right side.
    let ys = [-3.81, -1.27, 1.27, 3.81];
    let mut pads = vec![];
    for (i, y) in ys.iter().enumerate() {
        pads.push(tht(&(i + 1).to_string(), p(-3.81, *y), 1.6, 0.8, i == 0));
    }
    for (i, y) in ys.iter().rev().enumerate() {
        pads.push(tht(&(i + 5).to_string(), p(3.81, *y), 1.6, 0.8, false));
    }
    let mut graphics = silk_rect(-2.6, -5.1, 2.6, 5.1);
    graphics.push(silk_line(p(-0.8, -5.1), p(0.0, -4.3)));
    graphics.push(silk_line(p(0.0, -4.3), p(0.8, -5.1)));
    FootprintDef {
        pads,
        graphics,
        courtyard: [p(-4.7, -5.2), p(4.7, 5.2)],
        bodies: vec![
            bx(p(0.0, 0.0), 6.2, 10.0, [0x1a, 0x1a, 0x1c], 3.3),
            round(p(-1.8, -3.9), 0.9, [0x50, 0x50, 0x54], 3.3),
        ],
        ..def("DIP-8", "Dual in-line package, 8 pins, 2.54 mm pitch", "U")
    }
}

fn header_1x4() -> FootprintDef {
    let ys = [-3.81, -1.27, 1.27, 3.81];
    let pads = ys
        .iter()
        .enumerate()
        .map(|(i, y)| tht(&(i + 1).to_string(), p(0.0, *y), 1.7, 1.0, i == 0))
        .collect();
    let mut bodies = vec![bx(p(0.0, 0.0), 2.54, 10.16, [0x22, 0x22, 0x22], 8.5)];
    for y in ys {
        bodies.push(bx(p(0.0, y), 0.64, 0.64, GOLD, 0.0));
    }
    FootprintDef {
        pads,
        graphics: silk_rect(-1.27, -5.08, 1.27, 5.08),
        courtyard: [p(-1.4, -5.2), p(1.4, 5.2)],
        bodies,
        ..def("HDR-1x4", "Pin header 1x4, 2.54 mm pitch", "J")
    }
}

fn key_switch() -> FootprintDef {
    let mut graphics = silk_rect(-7.0, -7.0, 7.0, 7.0);
    graphics.push(FpGraphic::Circle {
        layer: Layer::TopOverlay,
        c: p(0.0, 0.0),
        r: Nm::from_mm(2.4),
        width: Nm::from_mm(SILK_WIDTH),
    });
    FootprintDef {
        pads: vec![tht("1", p(-3.81, -2.54), 2.3, 1.5, false), tht("2", p(2.54, -5.08), 2.3, 1.5, false)],
        graphics,
        courtyard: [p(-7.2, -7.2), p(7.2, 7.2)],
        npth: vec![(p(0.0, 0.0), Nm::from_mm(4.0))],
        bodies: vec![
            Body3d {
                alpha: 235,
                ..bx(p(0.0, 0.0), 14.0, 14.0, [0x2e, 0x2e, 0x32], 12.0)
            },
            bx(p(0.0, 0.0), 10.4, 10.4, [0x44, 0x44, 0x4a], 12.0),
            bx(p(0.0, 0.0), 1.2, 4.4, [0xc8, 0xc8, 0xcc], 12.0),
            bx(p(0.0, 0.0), 4.4, 1.2, [0xc8, 0xc8, 0xcc], 12.0),
        ],
        show_designator: true,
        ..def("KEY-SWITCH", "Mechanical key switch", "SW")
    }
}

fn mount_hole() -> FootprintDef {
    FootprintDef {
        pads: vec![tht("1", p(0.0, 0.0), 6.0, 3.2, false)],
        graphics: vec![FpGraphic::Circle {
            layer: Layer::TopOverlay,
            c: p(0.0, 0.0),
            r: Nm::from_mm(3.3),
            width: Nm::from_mm(SILK_WIDTH),
        }],
        courtyard: [p(-3.3, -3.3), p(3.3, 3.3)],
        ..def("HOLE-3.2", "Mounting hole 3.2 mm, plated 6.0 mm pad", "H")
    }
}

/// Names of the seven built-in footprints, in the order of the Place toolbar.
pub const FOOTPRINT_NAMES: [&str; 7] = ["RES-0603", "CAP-0603", "LED-0805", "DIP-8", "HDR-1x4", "KEY-SWITCH", "HOLE-3.2"];

/// The names the first versions gave the footprint kinds (`"kind": "Res0603"`), with their current names.
pub const LEGACY_FOOTPRINTS: [(&str, &str); 7] = [
    ("Res0603", "RES-0603"),
    ("Cap0603", "CAP-0603"),
    ("Led0805", "LED-0805"),
    ("Dip8", "DIP-8"),
    ("Header4", "HDR-1x4"),
    ("KeySwitch", "KEY-SWITCH"),
    ("MountHole", "HOLE-3.2"),
];

/// The current name of a footprint named by its first-version kind (`"Res0603"` -> `"RES-0603"`).
pub fn legacy_footprint_name(old: &str) -> Option<&'static str> {
    LEGACY_FOOTPRINTS.iter().find(|(o, _)| *o == old).map(|(_, n)| *n)
}

/// The seven footprints PCBCraft ships with, in the order of `FOOTPRINT_NAMES`.
pub fn builtin_footprints() -> Vec<FootprintDef> {
    vec![res_0603(), cap_0603(), led_0805(), dip_8(), header_1x4(), key_switch(), mount_hole()]
}

/// One built-in footprint by its name ("RES-0603", "DIP-8", ...).
/// A test point footprint name ("TP-Round-1.00", see `test_point`) gives its generated definition.
pub fn builtin_footprint(name: &str) -> Option<FootprintDef> {
    builtin_footprints()
        .into_iter()
        .find(|d| d.name == name)
        .or_else(|| super::test_point::TpSpec::parse(name).map(|s| s.def()))
}

// ---------------------------------------------------------------- board

impl Pcb {
    /// Copies the built-in definition `name` into the board, if the board does not have it yet.
    pub fn ensure_def(&mut self, name: &str) {
        if !self.fp_defs.contains_key(name) {
            if let Some(d) = builtin_footprint(name) {
                self.fp_defs.insert(name.to_string(), d);
            }
        }
    }

    /// Makes sure every footprint on the board has its definition in `fp_defs`.
    pub fn ensure_defs(&mut self) {
        let names: Vec<String> = self.footprints.iter().map(|f| f.footprint.clone()).collect();
        for name in names {
            self.ensure_def(&name);
        }
        self.ensure_net_classes();
    }

    pub fn def_of(&self, f: &Footprint) -> Option<&FootprintDef> {
        self.fp_defs.get(&f.footprint)
    }
}

/// Pad shapes saved before the shape set became Rect, Round, Slot and Custom (library format 8, workspace
/// format 19): `RoundRect { ratio_pct }` becomes a `Rect` whose `corner_radius` is that percent of the
/// shorter side, `Oval` becomes `Slot`, and a pad with a custom outline is `Custom`. The rewrite walks the
/// whole JSON value, so it covers a library file, a workspace and the board copies of definitions alike.
/// A radius on a stack entry (`stack.inner` / `stack.bottom`) cannot be kept: those entries become `Rect`
/// and take the pad's corner radius.
pub fn migrate_pad_shapes(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(map) => {
            if let Some(serde_json::Value::Array(pads)) = map.get_mut("pads") {
                for pad in pads.iter_mut().filter_map(|p| p.as_object_mut()) {
                    migrate_pad_object(pad);
                }
            }
            for child in map.values_mut() {
                migrate_pad_shapes(child);
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(migrate_pad_shapes),
        _ => {}
    }
}

/// One pad object of a saved definition (see `migrate_pad_shapes`).
fn migrate_pad_object(pad: &mut serde_json::Map<String, serde_json::Value>) {
    let size: Vec<f64> = pad
        .get("size")
        .and_then(|s| s.as_array())
        .map(|a| a.iter().map(|n| n.as_f64().unwrap_or(0.0)).collect())
        .unwrap_or_default();
    let short = if size.len() == 2 { size[0].min(size[1]) } else { 0.0 };
    let mut radius = pad.get("corner_radius").and_then(|r| r.as_f64()).unwrap_or(0.0);
    if let Some(shape) = pad.get("shape").cloned() {
        let (name, rr) = legacy_shape(&shape);
        if let Some(pct) = rr {
            radius = (short * pct as f64 / 100.0).round();
        }
        pad.insert("shape".into(), name.into());
    }
    if let Some(serde_json::Value::Object(stack)) = pad.get_mut("stack") {
        for key in ["inner", "bottom"] {
            if let Some(entry) = stack.get_mut(key).and_then(|e| e.as_array_mut()) {
                if let Some(first) = entry.first_mut() {
                    let (name, _) = legacy_shape(first);
                    *first = name.into();
                }
            }
        }
    }
    let custom = pad.get("custom").and_then(|c| c.as_array()).is_some_and(|c| !c.is_empty());
    if custom {
        pad.insert("shape".into(), "Custom".into());
    }
    pad.insert("corner_radius".into(), (radius as i64).into());
}

/// The new name of a saved shape, and the old round-rectangle percent when it was one.
fn legacy_shape(shape: &serde_json::Value) -> (&'static str, Option<u64>) {
    if let Some(rr) = shape.get("RoundRect") {
        return ("Rect", Some(rr.get("ratio_pct").and_then(|p| p.as_u64()).unwrap_or(0).min(100)));
    }
    match shape.as_str() {
        Some("Oval") | Some("Slot") => ("Slot", None),
        Some("Round") => ("Round", None),
        Some("Custom") => ("Custom", None),
        _ => ("Rect", None),
    }
}

/// Converts a format-1 footprint list in place: `"kind": "Res0603"` becomes `"footprint": "RES-0603"`.
/// `pcb` is the JSON object of a board (`DocKind::Pcb`).
pub fn migrate_pcb_v1_v2(pcb: &mut serde_json::Value) {
    let Some(fps) = pcb.get_mut("footprints").and_then(|f| f.as_array_mut()) else {
        return;
    };
    for fp in fps {
        let Some(obj) = fp.as_object_mut() else { continue };
        let Some(kind) = obj.remove("kind") else { continue };
        let name = kind
            .as_str()
            .map(|old| legacy_footprint_name(old).unwrap_or(old).to_string())
            .unwrap_or_default();
        obj.insert("footprint".into(), name.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Nm;

    #[test]
    fn courtyard_box_follows_the_drawn_courtyard_not_the_stored_one() {
        let mm = Nm::from_mm;
        let p = |x: f64, y: f64| [mm(x), mm(y)];
        // The stored box is stale: the drawn rectangle has moved and grown.
        let mut f = FootprintDef {
            courtyard: [p(0.0, 0.0), p(1.0, 1.0)],
            ..Default::default()
        };
        f.graphics.push(FpGraphic::Rect {
            layer: Layer::CourtyardTop,
            a: p(-2.0, -1.0),
            b: p(3.0, 4.0),
            width: mm(0.1),
            r: Nm::ZERO,
        });
        assert_eq!(f.courtyard_box(), [p(-2.0, -1.0), p(3.0, 4.0)]);
        // Bottom courtyard graphics count too, and a circle counts its whole extent.
        f.graphics.push(FpGraphic::Circle {
            layer: Layer::CourtyardBottom,
            c: p(5.0, 0.0),
            r: mm(1.0),
            width: mm(0.1),
        });
        assert_eq!(f.courtyard_box(), [p(-2.0, -1.0), p(6.0, 4.0)]);
        // Graphics on other layers do not bound it.
        f.graphics.push(FpGraphic::Rect {
            layer: Layer::TopOverlay,
            a: p(-50.0, -50.0),
            b: p(50.0, 50.0),
            width: mm(0.1),
            r: Nm::ZERO,
        });
        assert_eq!(f.courtyard_box(), [p(-2.0, -1.0), p(6.0, 4.0)]);
        // A definition with no courtyard drawing keeps its stored box.
        let bare = FootprintDef {
            courtyard: [p(0.0, 0.0), p(1.0, 1.0)],
            ..Default::default()
        };
        assert_eq!(bare.courtyard_box(), [p(0.0, 0.0), p(1.0, 1.0)]);
    }

    /// (number, pos x/y, size w/h, hole) in nanometres.
    type PadNm = (&'static str, [i64; 2], [i64; 2], i64);

    fn pads_nm(def: &FootprintDef) -> Vec<(String, [i64; 2], [i64; 2], i64)> {
        def.pads
            .iter()
            .map(|p| (p.number.clone(), [p.pos[0].0, p.pos[1].0], [p.size[0].0, p.size[1].0], p.hole.0))
            .collect()
    }

    fn check(name: &str, want: &[PadNm]) {
        let def = builtin_footprint(name).unwrap();
        let got = pads_nm(&def);
        let want: Vec<(String, [i64; 2], [i64; 2], i64)> = want.iter().map(|(n, p, s, h)| (n.to_string(), *p, *s, *h)).collect();
        assert_eq!(got, want, "{name}");
    }

    #[test]
    fn seven_builtins_with_unique_names_in_toolbar_order() {
        let defs = builtin_footprints();
        assert_eq!(defs.len(), 7);
        let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, FOOTPRINT_NAMES);
        let prefixes: Vec<&str> = defs.iter().map(|d| d.prefix.as_str()).collect();
        assert_eq!(prefixes, ["R", "C", "D", "U", "J", "SW", "H"]);
    }

    #[test]
    fn resistor_and_capacitor_pads() {
        check(
            "RES-0603",
            &[("1", [-800_000, 0], [900_000, 950_000], 0), ("2", [800_000, 0], [900_000, 950_000], 0)],
        );
        check(
            "CAP-0603",
            &[("1", [-800_000, 0], [900_000, 950_000], 0), ("2", [800_000, 0], [900_000, 950_000], 0)],
        );
    }

    #[test]
    fn led_pads() {
        check(
            "LED-0805",
            &[
                ("1", [-1_000_000, 0], [1_000_000, 1_300_000], 0),
                ("2", [1_000_000, 0], [1_000_000, 1_300_000], 0),
            ],
        );
    }

    #[test]
    fn dip8_pads_run_down_then_up() {
        check(
            "DIP-8",
            &[
                ("1", [-3_810_000, -3_810_000], [1_600_000, 1_600_000], 800_000),
                ("2", [-3_810_000, -1_270_000], [1_600_000, 1_600_000], 800_000),
                ("3", [-3_810_000, 1_270_000], [1_600_000, 1_600_000], 800_000),
                ("4", [-3_810_000, 3_810_000], [1_600_000, 1_600_000], 800_000),
                ("5", [3_810_000, 3_810_000], [1_600_000, 1_600_000], 800_000),
                ("6", [3_810_000, 1_270_000], [1_600_000, 1_600_000], 800_000),
                ("7", [3_810_000, -1_270_000], [1_600_000, 1_600_000], 800_000),
                ("8", [3_810_000, -3_810_000], [1_600_000, 1_600_000], 800_000),
            ],
        );
    }

    #[test]
    fn header_pads() {
        check(
            "HDR-1x4",
            &[
                ("1", [0, -3_810_000], [1_700_000, 1_700_000], 1_000_000),
                ("2", [0, -1_270_000], [1_700_000, 1_700_000], 1_000_000),
                ("3", [0, 1_270_000], [1_700_000, 1_700_000], 1_000_000),
                ("4", [0, 3_810_000], [1_700_000, 1_700_000], 1_000_000),
            ],
        );
    }

    #[test]
    fn key_switch_pads_and_npth() {
        check(
            "KEY-SWITCH",
            &[
                ("1", [-3_810_000, -2_540_000], [2_300_000, 2_300_000], 1_500_000),
                ("2", [2_540_000, -5_080_000], [2_300_000, 2_300_000], 1_500_000),
            ],
        );
        let def = builtin_footprint("KEY-SWITCH").unwrap();
        assert_eq!(def.npth, vec![([Nm(0), Nm(0)], Nm(4_000_000))]);
        assert!(def.show_designator, "switches show SW1.. on the silkscreen, as the editor does");
    }

    #[test]
    fn mount_hole_pad() {
        check("HOLE-3.2", &[("1", [0, 0], [6_000_000, 6_000_000], 3_200_000)]);
    }

    #[test]
    fn courtyards_match_the_old_bounding_boxes() {
        let c = |name: &str| {
            let d = builtin_footprint(name).unwrap();
            [d.courtyard[0][0].0, d.courtyard[0][1].0, d.courtyard[1][0].0, d.courtyard[1][1].0]
        };
        assert_eq!(c("RES-0603"), [-1_600_000, -950_000, 1_600_000, 950_000]);
        assert_eq!(c("LED-0805"), [-2_300_000, -1_100_000, 2_000_000, 1_100_000]);
        assert_eq!(c("DIP-8"), [-4_700_000, -5_200_000, 4_700_000, 5_200_000]);
        assert_eq!(c("HDR-1x4"), [-1_400_000, -5_200_000, 1_400_000, 5_200_000]);
        assert_eq!(c("KEY-SWITCH"), [-7_200_000, -7_200_000, 7_200_000, 7_200_000]);
        assert_eq!(c("HOLE-3.2"), [-3_300_000, -3_300_000, 3_300_000, 3_300_000]);
    }

    #[test]
    fn serde_round_trip_for_every_builtin() {
        for d in builtin_footprints() {
            let json = serde_json::to_string(&d).unwrap();
            let back: FootprintDef = serde_json::from_str(&json).unwrap();
            assert_eq!(back, d);
        }
    }

    #[test]
    fn migrates_v1_footprint_kinds_to_def_names() {
        let mut v: serde_json::Value = serde_json::from_str(
            r#"{"footprints": [
                {"kind": "Res0603", "designator": "R1", "pos": [0, 0]},
                {"kind": "KeySwitch", "designator": "SW1", "pos": [0, 0]},
                {"kind": "MountHole", "designator": "H1", "pos": [0, 0]}
            ]}"#,
        )
        .unwrap();
        migrate_pcb_v1_v2(&mut v);
        let fps = v["footprints"].as_array().unwrap();
        assert_eq!(fps[0]["footprint"], "RES-0603");
        assert_eq!(fps[1]["footprint"], "KEY-SWITCH");
        assert_eq!(fps[2]["footprint"], "HOLE-3.2");
        assert!(fps.iter().all(|f| f.get("kind").is_none()));
        assert_eq!(fps[0]["designator"], "R1");
    }

    #[test]
    fn ensure_defs_adds_only_the_missing_builtins() {
        let mut pcb = Pcb::default();
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            footprint: "DIP-8".into(),
            designator: "U1".into(),
            comment: String::new(),
            pos: [Nm::ZERO; 2],
            rot_deg: 0.0,
            bottom: false,
            uid: 0,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb.ensure_defs();
        assert_eq!(pcb.fp_defs.len(), 1);
        assert!(pcb.def_of(&pcb.footprints[0]).is_some());
    }

    #[test]
    fn footprints_saved_before_texts_read_with_none() {
        let d = builtin_footprint("RES-0603").unwrap();
        let mut v = serde_json::to_value(&d).unwrap();
        v.as_object_mut().unwrap().remove("texts");
        let back: FootprintDef = serde_json::from_value(v).unwrap();
        assert!(back.texts.is_empty());
        assert_eq!(back.pads, d.pads);
    }

    #[test]
    fn a_text_round_trips_with_its_style_and_its_kind_comes_from_its_content() {
        let t = FpText {
            layer: Layer::BottomOverlay,
            pos: [Nm::from_mm(1.0), Nm::from_mm(-2.0)],
            text: ".Designator".into(),
            height: Nm::from_mm(0.8),
            rot_deg: 90.0,
            style: Some(TextStyle {
                bold: true,
                font: "Mono".into(),
                ..TextStyle::default()
            }),
        };
        let mut d = builtin_footprint("CAP-0603").unwrap();
        d.texts.push(t.clone());
        let back: FootprintDef = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back.texts, vec![t.clone()]);
        assert_eq!(t.kind(), FpTextKind::Designator);
        assert_eq!(back.designator_text().map(|x| x.height), Some(Nm::from_mm(0.8)));
        let v = FpText {
            text: " .Value ".into(),
            ..t.clone()
        };
        assert_eq!(v.kind(), FpTextKind::Value);
        assert_eq!(
            FpText {
                text: "R.Designator-x".into(),
                ..t
            }
            .kind(),
            FpTextKind::Free
        );
    }

    #[test]
    fn placeholders_are_filled_inside_a_text() {
        assert_eq!(expand_placeholders("[.Designator] .Value", "R7", "10k"), "[R7] 10k");
        assert_eq!(expand_placeholders("plain", "R7", "10k"), "plain");
    }
}

#[cfg(test)]
mod pad_model_tests {
    use super::*;

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    #[test]
    fn anchor_point_is_the_centre_for_the_centre_anchor_and_a_box_corner_otherwise() {
        let mut p = PadDef {
            pos: [mm(10.0), mm(5.0)],
            size: [mm(2.0), mm(1.0)],
            ..Default::default()
        };
        assert_eq!(p.anchor_point(), p.pos);
        p.anchor = Anchor::TopLeft;
        assert_eq!(p.anchor_point(), [mm(9.0), mm(4.5)]);
        p.anchor = Anchor::BottomRight;
        assert_eq!(p.anchor_point(), [mm(11.0), mm(5.5)]);
        p.anchor = Anchor::TopCentre;
        assert_eq!(p.anchor_point(), [mm(10.0), mm(4.5)]);
    }

    #[test]
    fn anchor_point_turns_with_the_pad() {
        let mut p = PadDef {
            pos: [mm(0.0), mm(0.0)],
            size: [mm(2.0), mm(1.0)],
            anchor: Anchor::TopRight,
            rot_deg: 90.0,
            ..Default::default()
        };
        // Top right of a 2 x 1 box is (1, -0.5); turned 90 degrees (y down) it becomes (0.5, 1).
        let a = p.anchor_point();
        assert!((a[0].mm() - 0.5).abs() < 1e-6 && (a[1].mm() - 1.0).abs() < 1e-6, "{a:?}");
        p.rot_deg = 0.0;
        p.set_anchor_point([mm(3.0), mm(4.0)]);
        assert_eq!(p.anchor_point(), [mm(3.0), mm(4.0)]);
        assert_eq!(p.pos, [mm(2.0), mm(4.5)], "the centre moves by the same amount, the size stays");
        assert_eq!(p.size, [mm(2.0), mm(1.0)]);
    }

    #[test]
    fn anchor_grid_cells_match_the_anchors() {
        assert_eq!(Anchor::from_cell(0, 0), Anchor::TopLeft);
        assert_eq!(Anchor::from_cell(1, 1), Anchor::Centre);
        assert_eq!(Anchor::from_cell(2, 2), Anchor::BottomRight);
        assert_eq!(Anchor::from_cell(1, 2), Anchor::BottomCentre);
    }

    #[test]
    fn a_pad_saved_before_the_new_fields_reads_with_the_old_look() {
        let old = r#"{"number":"1","pos":[0,0],"size":[1000000,1000000],"shape":"Rect","hole":0,"layers":"Top","rot_deg":0.0,"paste":true,"mask_expansion":0}"#;
        let p: PadDef = serde_json::from_str(old).unwrap();
        assert_eq!((p.mask, p.anchor, p.hole_rot_deg), (PadMask::Exposed, Anchor::Centre, 0.0));
        assert!(p.custom.is_empty() && p.slot == Nm::ZERO);
    }

    #[test]
    fn a_tented_pad_round_trips() {
        let p = PadDef {
            mask: PadMask::Tented,
            anchor: Anchor::BottomLeft,
            hole_rot_deg: 90.0,
            ..Default::default()
        };
        let back: PadDef = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }
}

#[cfg(test)]
mod layer_tests {
    use super::*;

    #[test]
    fn the_standard_layers_come_first_with_both_courtyards_and_mechanical_1() {
        let d = FootprintDef::default();
        let list = d.layer_list();
        assert_eq!(list[0], Layer::Top);
        assert!(list.contains(&Layer::CourtyardTop) && list.contains(&Layer::CourtyardBottom));
        assert!(list.contains(&Layer::Mechanical(1)));
        assert_eq!(d.layer_name(Layer::CourtyardBottom), "Bottom Courtyard");
    }

    #[test]
    fn a_layer_is_added_renamed_and_the_names_survive_a_save() {
        let mut d = FootprintDef::default();
        let l = d.add_layer().unwrap();
        assert_eq!(l, Layer::Mechanical(2));
        assert!(d.rename_layer(l, "  Glue dots "));
        assert_eq!(d.layer_name(l), "Glue dots");
        assert!(d.rename_layer(Layer::Top, "Signal"));
        assert_eq!(d.layer_name(Layer::Top), "Signal");
        assert!(!d.rename_layer(Layer::Mechanical(9), "Not a layer"));
        let back: FootprintDef = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back.layer_name(l), "Glue dots");
        assert_eq!(back.layer_name(Layer::Top), "Signal");
        assert_eq!(back.layers.added, vec![Layer::Mechanical(2)]);
        assert!(back.layer_list().contains(&l));
    }

    #[test]
    fn renaming_to_the_own_name_or_to_nothing_drops_the_name_and_numbers_are_not_reused() {
        let mut d = FootprintDef::default();
        let a = d.add_layer().unwrap();
        let b = d.add_layer().unwrap();
        assert_eq!((a, b), (Layer::Mechanical(2), Layer::Mechanical(3)));
        d.rename_layer(a, "Mask");
        d.rename_layer(a, "Mechanical 2");
        assert!(d.layers.names.is_empty());
        d.rename_layer(b, "Keep");
        d.rename_layer(b, "   ");
        assert_eq!(d.layer_name(b), "Mechanical 3");
    }

    #[test]
    fn a_footprint_saved_without_layers_reads_with_the_standard_set() {
        let mut v = serde_json::to_value(builtin_footprint("RES-0603").unwrap()).unwrap();
        v.as_object_mut().unwrap().remove("layers");
        let d: FootprintDef = serde_json::from_value(v).unwrap();
        assert!(d.layers.added.is_empty() && d.layers.names.is_empty());
        assert_eq!(d.layer_list(), STANDARD_FP_LAYERS.to_vec());
    }
}

#[cfg(test)]
mod pad_shape_tests {
    use super::*;
    use serde_json::json;

    /// A footprint saved in the old shape set (library format 7 / workspace format 18).
    fn old_pad(shape: serde_json::Value, size: [i64; 2], custom: Vec<[i64; 2]>) -> serde_json::Value {
        json!({
            "number": "1", "pos": [0, 0], "size": size, "shape": shape, "hole": 0, "layers": "Top",
            "rot_deg": 0.0, "paste": true, "mask_expansion": 0, "custom": custom
        })
    }

    fn migrated(pad: serde_json::Value) -> PadDef {
        let mut v = serde_json::to_value(FootprintDef::default()).expect("a footprint is JSON");
        v["pads"] = json!([pad]);
        migrate_pad_shapes(&mut v);
        serde_json::from_value::<FootprintDef>(v).expect("the migrated footprint reads").pads.remove(0)
    }

    #[test]
    fn a_round_rectangle_becomes_a_rect_with_its_percent_of_the_short_side() {
        // 2 mm x 1 mm at 30 %: the radius is 0.3 of the 1 mm short side.
        let p = migrated(old_pad(json!({ "RoundRect": { "ratio_pct": 30 } }), [2_000_000, 1_000_000], vec![]));
        assert_eq!(p.shape, PadShape::Rect);
        assert_eq!(p.corner_radius, Nm(300_000));
        assert_eq!(p.size, [Nm(2_000_000), Nm(1_000_000)]);
    }

    #[test]
    fn an_oval_becomes_a_slot_and_keeps_its_size() {
        let p = migrated(old_pad(json!("Oval"), [1_600_000, 800_000], vec![]));
        assert_eq!(p.shape, PadShape::Slot);
        assert_eq!(p.corner_radius, Nm::ZERO);
        assert_eq!(p.size, [Nm(1_600_000), Nm(800_000)]);
    }

    #[test]
    fn a_round_and_a_rect_keep_their_shape() {
        assert_eq!(migrated(old_pad(json!("Round"), [1_000_000, 1_000_000], vec![])).shape, PadShape::Round);
        let r = migrated(old_pad(json!("Rect"), [1_000_000, 500_000], vec![]));
        assert_eq!((r.shape, r.corner_radius), (PadShape::Rect, Nm::ZERO));
    }

    #[test]
    fn a_custom_outline_is_custom_and_keeps_its_points() {
        let p = migrated(old_pad(
            json!("Rect"),
            [2_000_000, 2_000_000],
            vec![[0, -1_000_000], [1_000_000, 1_000_000], [-1_000_000, 1_000_000]],
        ));
        assert_eq!(p.shape, PadShape::Custom);
        assert_eq!(p.custom.len(), 3);
    }

    #[test]
    fn stack_copper_shapes_are_converted_too() {
        let mut pad = old_pad(json!("Round"), [1_000_000, 1_000_000], vec![]);
        pad["stack"] =
            json!({ "inner": [{ "RoundRect": { "ratio_pct": 50 } }, [800000, 800000]], "bottom": ["Oval", [1200000, 600000]], "remove_unused_inner": false });
        let p = migrated(pad);
        let stack = p.stack.expect("the stack reads");
        assert_eq!(stack.inner, (PadShape::Rect, [Nm(800_000), Nm(800_000)]));
        assert_eq!(stack.bottom, (PadShape::Slot, [Nm(1_200_000), Nm(600_000)]));
    }

    #[test]
    fn the_removed_names_still_read_without_the_migration() {
        // Serde reads the removed names (Oval, RoundRect) as the new shapes, so an old file never fails to load.
        let p: PadShape = serde_json::from_value(json!("Oval")).unwrap();
        assert_eq!(p, PadShape::Slot);
        let p: PadShape = serde_json::from_value(json!({ "RoundRect": { "ratio_pct": 25 } })).unwrap();
        assert_eq!(p, PadShape::Rect);
    }

    #[test]
    fn the_corner_radius_round_trips() {
        let p = PadDef {
            shape: PadShape::Rect,
            corner_radius: Nm::from_mm(0.2),
            ..Default::default()
        };
        let back: PadDef = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back.corner_radius, Nm::from_mm(0.2));
    }
}

#[cfg(test)]
mod round_rect_tests {
    use super::*;

    fn p(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    #[test]
    fn an_old_rectangle_loads_with_square_corners_and_a_round_one_round_trips() {
        let square = FpGraphic::Rect {
            layer: Layer::TopOverlay,
            a: p(-1.0, -1.0),
            b: p(1.0, 1.0),
            width: Nm::from_mm(0.1),
            r: Nm::ZERO,
        };
        let mut v = serde_json::to_value(&square).unwrap();
        assert!(v["Rect"].get("r").is_none(), "no radius is written for square corners");
        v["Rect"].as_object_mut().unwrap().remove("r");
        assert_eq!(serde_json::from_value::<FpGraphic>(v).unwrap(), square);
        let round = FpGraphic::Rect {
            layer: Layer::TopOverlay,
            a: p(-1.0, -1.0),
            b: p(1.0, 1.0),
            width: Nm::from_mm(0.1),
            r: Nm::from_mm(0.3),
        };
        let back: FpGraphic = serde_json::from_str(&serde_json::to_string(&round).unwrap()).unwrap();
        assert_eq!(back, round);
    }

    #[test]
    fn round_corners_are_quarter_arcs_joined_to_the_sides() {
        let g = FpGraphic::Rect {
            layer: Layer::TopOverlay,
            a: p(2.0, 1.0),
            b: p(-2.0, -1.0),
            width: Nm::from_mm(0.1),
            r: Nm::from_mm(0.5),
        };
        let prims = g.primitives();
        assert_eq!(prims.len(), 8);
        // Every arc end meets a side's end: the outline is one closed path.
        let mut ends: Vec<[f64; 2]> = vec![];
        for s in &prims {
            match s {
                FpGraphic::Arc { c, r, start_deg, end_deg, .. } => {
                    for d in [*start_deg, *end_deg] {
                        let t = (d as f64).to_radians();
                        ends.push([c[0].mm64() + r.mm64() * t.cos(), c[1].mm64() + r.mm64() * t.sin()]);
                    }
                }
                FpGraphic::Line { a, b, .. } => ends.extend([[a[0].mm64(), a[1].mm64()], [b[0].mm64(), b[1].mm64()]]),
                _ => panic!("only lines and arcs"),
            }
        }
        for e in &ends {
            let n = ends.iter().filter(|q| (q[0] - e[0]).abs() < 1e-6 && (q[1] - e[1]).abs() < 1e-6).count();
            assert_eq!(n, 2, "{e:?} meets one other end");
        }
        // A radius past half the shorter side is limited to it: the short sides vanish.
        let big = FpGraphic::Rect {
            layer: Layer::TopOverlay,
            a: p(2.0, 1.0),
            b: p(-2.0, -1.0),
            width: Nm::from_mm(0.1),
            r: Nm::from_mm(5.0),
        };
        assert_eq!(big.primitives().len(), 6);
    }
}
