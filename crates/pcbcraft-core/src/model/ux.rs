//! Format 6: board guides and snap targets, project version, sheet templates
//! (title block). Every field has a serde default that means "as before".

use crate::units::Nm;
use serde::{Deserialize, Serialize};

/// A guide of the board, drawn in the 2D view only: an infinite line, horizontal (`y = at`) or vertical
/// (`x = at`), or a circle when `circle` is set. `at` is in board coordinates (nm, like every `Pcb` length).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Guide {
    /// Horizontal line (`y = at`) when true, vertical (`x = at`) when false. Ignored by a circle.
    pub horizontal: bool,
    /// The line position (nm). Ignored by a circle.
    pub at: Nm,
    /// RGBA; default light yellow (`GUIDE_COLOR`).
    pub color: [u8; 4],
    pub visible: bool,
    /// A circular guide: centre x, centre y and radius (nm, board coordinates). When set, `horizontal` and `at`
    /// are ignored. Older files have none, so they hold lines only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle: Option<[Nm; 3]>,
}

/// Default colour of a new guide (light yellow).
pub const GUIDE_COLOR: [u8; 4] = [0xff, 0xf2, 0x9a, 0xff];

impl Guide {
    /// A line guide: horizontal (`y = at`) or vertical (`x = at`), visible, in the default colour.
    pub fn new(horizontal: bool, at: Nm) -> Self {
        Guide {
            horizontal,
            at,
            color: GUIDE_COLOR,
            visible: true,
            circle: None,
        }
    }

    /// A circular guide with its centre `c` (board nm) and radius `r`, visible, in the default colour.
    pub fn circle(c: crate::units::Pt, r: Nm) -> Self {
        Guide {
            horizontal: true,
            at: c[1],
            color: GUIDE_COLOR,
            visible: true,
            circle: Some([c[0], c[1], r]),
        }
    }
}

/// What a track end (and other board tools) snap to. Any combination; all off = free cursor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SnapTargets {
    /// Pad and via centres (and other hotspots: track ends). Files saved with the separate `tracks` / `vias`
    /// flags of format 39 still open: those fields are ignored.
    pub pads: bool,
    /// Grid intersections (`Pcb::grid`, counted from the user origin).
    pub grid: bool,
    /// Crossings of two visible guides (and points on one guide).
    pub guides: bool,
}

impl Default for SnapTargets {
    fn default() -> Self {
        SnapTargets {
            pads: true,
            grid: true,
            guides: true,
        }
    }
}

/// Version of a project: Major.Minor (shown in the project tree).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectVersion {
    pub major: u32,
    pub minor: u32,
}

impl Default for ProjectVersion {
    fn default() -> Self {
        ProjectVersion { major: 1, minor: 0 }
    }
}

impl std::fmt::Display for ProjectVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// Corner of the sheet where the title block sits. The block's coordinates count from this corner, and
/// x and y are positive into the sheet: x runs right from a left corner and left from a right one, y runs
/// down from a top corner and up from a bottom one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TbAnchor {
    TopLeft,
    TopRight,
    BottomLeft,
    /// The default (format 10 and before: the block sat in the bottom-right corner).
    #[default]
    BottomRight,
}

impl TbAnchor {
    pub const ALL: [TbAnchor; 4] = [TbAnchor::TopLeft, TbAnchor::TopRight, TbAnchor::BottomLeft, TbAnchor::BottomRight];

    /// The anchor is on the left edge of the border.
    pub fn left(self) -> bool {
        matches!(self, TbAnchor::TopLeft | TbAnchor::BottomLeft)
    }

    /// The anchor is on the top edge of the border.
    pub fn top(self) -> bool {
        matches!(self, TbAnchor::TopLeft | TbAnchor::TopRight)
    }

    pub fn label(self) -> &'static str {
        match self {
            TbAnchor::TopLeft => "Top left",
            TbAnchor::TopRight => "Top right",
            TbAnchor::BottomLeft => "Bottom left",
            TbAnchor::BottomRight => "Bottom right",
        }
    }
}

/// Frame (border) style of a sheet, drawn with the title block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FrameStyle {
    /// No line: the work area is the paper less the margin.
    None,
    /// One line at the margin (16 units from the paper edge by default).
    Simple,
    /// Two lines: the outer one 16 units from the paper edge, the inner one at the margin.
    Double,
    /// Two lines with zone marks between them: numbers along the top and bottom, letters on the sides.
    #[default]
    Zones,
}

impl FrameStyle {
    pub const ALL: [FrameStyle; 4] = [FrameStyle::None, FrameStyle::Simple, FrameStyle::Double, FrameStyle::Zones];

    pub fn label(self) -> &'static str {
        match self {
            FrameStyle::None => "None",
            FrameStyle::Simple => "Simple",
            FrameStyle::Double => "Double",
            FrameStyle::Zones => "Zones",
        }
    }
}

/// Distance of the outer border line from the paper edge (sheet units).
pub const OUTER_INSET: f32 = 16.0;
/// Default distance of the inner border line (Zones frame), from the paper edge.
pub const INNER_INSET: f32 = 32.0;
/// Default distance of a Double frame's inner line from the paper edge.
pub const DOUBLE_INSET: f32 = 20.0;

/// Where the border lines of a sheet are, in sheet units from the paper edge. The inner rectangle is the
/// work area that the title block sits in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub outer: f32,
    pub inner: f32,
    pub draw_outer: bool,
    pub draw_inner: bool,
    /// (columns, rows) of the zones, when the frame has zone marks.
    pub zones: Option<[u32; 2]>,
}

impl Border {
    /// The border of a sheet drawn without a template: its own zone fields, as before.
    pub fn of_sheet(show_zones: bool, zones: [u32; 2]) -> Border {
        if show_zones {
            Border {
                outer: OUTER_INSET,
                inner: INNER_INSET,
                draw_outer: true,
                draw_inner: true,
                zones: Some(zones.map(|z| z.max(1))),
            }
        } else {
            Border {
                outer: OUTER_INSET,
                inner: OUTER_INSET,
                draw_outer: true,
                draw_inner: false,
                zones: None,
            }
        }
    }
}

/// One text of a title block: fixed text, or `=Name` for a parameter (sheet `params`, or the
/// special `=Title`, `=SheetNumber`, `=SheetTotal`, `=Date`, `=ProjectName`, `=Version`, `=Variant`).
/// Positions are in sheet units (10 mil) from the block's origin corner (`SheetTemplate::origin`), x and y
/// positive into the block; the text's top-left corner is at (x, y).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TbText {
    pub x: f32,
    pub y: f32,
    pub text: String,
    /// Height in sheet units.
    pub size: f32,
    pub bold: bool,
    /// How the text sits on its point, in reading direction (format 11; default left).
    #[serde(default)]
    pub align: TbAlign,
    /// Where the point sits on the text box, vertically (format 14; default top). With `align` this is the
    /// 3 x 3 anchor of the text: the origin point stays put and the box hangs around it.
    #[serde(default)]
    pub valign: TbVAlign,
}

/// Vertical position of a text's origin on its box (with `TbAlign`, the 3 x 3 anchor of `TbText`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TbVAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// Horizontal alignment of a text on its point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TbAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// A line of a title block, same coordinates as `TbText`. `width` in sheet units; 0 = the thin line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TbLine {
    pub a: [f32; 2],
    pub b: [f32; 2],
    #[serde(default)]
    pub width: f32,
}

/// An arc (format 11): centre, radius, and the start and end angles in degrees, counter-clockwise from the
/// first axis of the block (the sweep goes from `start` counter-clockwise to `end`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TbArc {
    pub center: [f32; 2],
    pub r: f32,
    pub start: f32,
    pub end: f32,
    #[serde(default)]
    pub width: f32,
}

impl TbArc {
    /// The arc as a polyline (about one point every 5 degrees, at least two points).
    pub fn points(&self) -> Vec<[f32; 2]> {
        let sweep = (self.end - self.start).rem_euclid(360.0);
        let n = ((sweep / 5.0).ceil() as usize).max(2);
        (0..=n)
            .map(|i| {
                let a = (self.start + sweep * i as f32 / n as f32).to_radians();
                [self.center[0] + self.r * a.cos(), self.center[1] + self.r * a.sin()]
            })
            .collect()
    }
}

/// A circle (format 11): centre and radius; `filled` paints the disc.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TbCircle {
    pub center: [f32; 2],
    pub r: f32,
    #[serde(default)]
    pub filled: bool,
    #[serde(default)]
    pub width: f32,
}

/// A cubic Bezier curve (format 11): start point, two control points and end point.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TbCurve {
    pub pts: [[f32; 2]; 4],
    #[serde(default)]
    pub width: f32,
}

impl TbCurve {
    /// The curve as a polyline of 24 segments.
    pub fn points(&self) -> Vec<[f32; 2]> {
        let [p0, p1, p2, p3] = self.pts;
        (0..=24)
            .map(|i| {
                let t = i as f32 / 24.0;
                let u = 1.0 - t;
                let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                [a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0], a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1]]
            })
            .collect()
    }
}

/// A rectangle (format 11) from corner `a` to the opposite corner `b`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TbRect {
    pub a: [f32; 2],
    pub b: [f32; 2],
    #[serde(default)]
    pub width: f32,
}

impl TbRect {
    /// The four corners, in order.
    pub fn points(&self) -> Vec<[f32; 2]> {
        vec![self.a, [self.b[0], self.a[1]], self.b, [self.a[0], self.b[1]]]
    }
}

/// A picture of the block (format 11): a PNG or JPEG kept inside the template (`data`, the base64 of the
/// file's bytes), so a saved template carries its logo. The box runs from (`x`, `y`) to (`x + w`, `y + h`)
/// in block coordinates (sheet units); `px` is the picture's size in pixels (0 = unknown) and sets the
/// height when `keep_aspect` is on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TbImage {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default = "yes")]
    pub keep_aspect: bool,
    #[serde(default)]
    pub px: [u32; 2],
    /// File name, shown in the placeholder box when the picture cannot be drawn.
    pub name: String,
    /// Base64 of the file bytes.
    pub data: String,
}

fn yes() -> bool {
    true
}

/// Pictures above this size (file bytes) are worth a warning: they make the workspace file large.
pub const IMAGE_WARN_BYTES: usize = 2_000_000;

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 (with padding) of `bytes`.
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        for k in 0..4 {
            if k <= c.len() {
                out.push(B64[((n >> (18 - 6 * k)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The bytes of a base64 string (padding and line breaks are skipped); None when it is not base64.
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for ch in s.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// A sheet template: paper and the title block drawn on every schematic sheet of the project that
/// uses it (`Project::sheet_template`). Kept as a project document (`DocKind::SheetTemplate`) and in
/// the general library (`StoreKind::Templates`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SheetTemplate {
    /// Paper name as `Sheet::paper` uses it ("A4", "A3", "Letter", ...).
    pub paper: String,
    /// Format 6 flag, kept for old templates: used when `frame` is None (true = Zones, false = Simple).
    pub show_zones: bool,
    pub zones_h: u32,
    pub zones_v: u32,
    /// Frame style (format 11); None = from `show_zones`.
    pub frame: Option<FrameStyle>,
    /// Distance of the inner border line from the paper edge, sheet units (format 11); None = the style's default.
    pub margin: Option<f32>,
    /// Corner of the sheet the block sits in (format 15; the format 11-14 field `anchor` is read here).
    #[serde(alias = "anchor")]
    pub sheet_corner: TbAnchor,
    /// Corner of the block the element coordinates count from (format 15). None = `sheet_corner`, which is
    /// how templates saved before format 15 read. Use `origin()` to read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<TbAnchor>,
    /// Block size (width, height) in sheet units, from the block's corners.
    pub size: [f32; 2],
    pub lines: Vec<TbLine>,
    pub texts: Vec<TbText>,
    /// Format 11: arcs, circles, curves and rectangles of the block.
    pub arcs: Vec<TbArc>,
    pub circles: Vec<TbCircle>,
    pub curves: Vec<TbCurve>,
    pub rects: Vec<TbRect>,
    /// Format 11: pictures (logos) of the block, with their data inside.
    pub images: Vec<TbImage>,
    /// Parameters a new sheet gets (name → default value), e.g. CompanyName.
    pub params: Vec<(String, String)>,
    /// Size of one schematic unit U in millimetres (format 18, "1 U ="). Every schematic that uses this
    /// template counts its grid and coordinates in U; the paper and the block keep their size on paper.
    #[serde(default = "default_unit_mm")]
    pub unit_mm: f32,
    /// Where the grid of a schematic that uses this template starts (format 18; default the top-left corner).
    #[serde(default)]
    pub grid_origin: GridOrigin,
    /// Reach of the electrical hotspots when the cursor cross snaps to them, in sheet units (format 22).
    #[serde(default = "default_snap_distance")]
    pub snap_distance: f32,
    /// Default font of the texts of a schematic that uses this template: "" = the default font, "Mono" = monospace
    /// (format 22).
    #[serde(default)]
    pub font: String,
    /// Colour of the sheet border: the frame lines and the zone marks (format 23). None = black. The title
    /// block's own lines and texts keep their colours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_color: Option<[u8; 3]>,
}

/// The serde default of `SheetTemplate::snap_distance`: 4 sheet units (0.4 U, 1.016 mm), the reach earlier
/// builds used for the hotspots.
pub fn default_snap_distance() -> f32 {
    4.0
}

/// Where on the sheet the grid starts (format 18): one of the nine points of the paper, in sheet units from
/// the paper's top-left corner. The grid lines and the snap pass through it; the shown X/Y count from it.
/// `TopLeft` (the paper's corner) is the grid every schematic had before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GridOrigin {
    #[default]
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl GridOrigin {
    /// All nine points, row by row from the top.
    pub const ALL: [GridOrigin; 9] = [
        GridOrigin::TopLeft,
        GridOrigin::TopCenter,
        GridOrigin::TopRight,
        GridOrigin::CenterLeft,
        GridOrigin::Center,
        GridOrigin::CenterRight,
        GridOrigin::BottomLeft,
        GridOrigin::BottomCenter,
        GridOrigin::BottomRight,
    ];

    /// The point on a paper of `paper` size (sheet units, from its top-left corner).
    pub fn point(self, paper: [f32; 2]) -> [f32; 2] {
        let (fx, fy) = match self {
            GridOrigin::TopLeft => (0.0, 0.0),
            GridOrigin::TopCenter => (0.5, 0.0),
            GridOrigin::TopRight => (1.0, 0.0),
            GridOrigin::CenterLeft => (0.0, 0.5),
            GridOrigin::Center => (0.5, 0.5),
            GridOrigin::CenterRight => (1.0, 0.5),
            GridOrigin::BottomLeft => (0.0, 1.0),
            GridOrigin::BottomCenter => (0.5, 1.0),
            GridOrigin::BottomRight => (1.0, 1.0),
        };
        [paper[0] * fx, paper[1] * fy]
    }
}

/// The serde default of `SheetTemplate::unit_mm`: 2.54 mm (100 mil), as schematics always were.
pub fn default_unit_mm() -> f32 {
    crate::model::DEFAULT_UNIT_MM
}

impl SheetTemplate {
    /// The frame style: `frame`, else the old `show_zones` flag.
    pub fn frame_style(&self) -> FrameStyle {
        self.frame.unwrap_or(if self.show_zones { FrameStyle::Zones } else { FrameStyle::Simple })
    }

    /// The corner of the block the element coordinates count from (`origin`, else the sheet corner).
    pub fn origin(&self) -> TbAnchor {
        self.origin.unwrap_or(self.sheet_corner)
    }

    /// A copy whose geometry is multiplied by `k` (`crate::model::tpl_scale`): the block in sheet units of a
    /// schematic whose U is not 2.54 mm. Lengths, sizes and widths scale; angles, pixels and anchors do not.
    /// `unit_mm` is kept, so the copy still says which U it was scaled for.
    pub fn scaled(&self, k: f32) -> SheetTemplate {
        let mut t = self.clone();
        let sp = |p: &mut [f32; 2]| *p = [p[0] * k, p[1] * k];
        t.size = [self.size[0] * k, self.size[1] * k];
        t.margin = self.margin.map(|m| m * k);
        for l in &mut t.lines {
            sp(&mut l.a);
            sp(&mut l.b);
            l.width *= k;
        }
        for x in &mut t.texts {
            x.x *= k;
            x.y *= k;
            x.size *= k;
        }
        for a in &mut t.arcs {
            sp(&mut a.center);
            a.r *= k;
            a.width *= k;
        }
        for c in &mut t.circles {
            sp(&mut c.center);
            c.r *= k;
            c.width *= k;
        }
        for c in &mut t.curves {
            for p in &mut c.pts {
                sp(p);
            }
            c.width *= k;
        }
        for r in &mut t.rects {
            sp(&mut r.a);
            sp(&mut r.b);
            r.width *= k;
        }
        for i in &mut t.images {
            i.x *= k;
            i.y *= k;
            i.w *= k;
            i.h *= k;
        }
        t
    }

    /// Moves the coordinate origin to corner `to` of the block without moving anything on the sheet: every
    /// element's coordinates are mirrored where the origin's x or y side changes (arc angles follow).
    pub fn set_origin(&mut self, to: TbAnchor) {
        let from = self.origin();
        self.origin = Some(to);
        if from == to {
            return;
        }
        let [w, h] = self.size;
        let (fx, fy) = (from.left() != to.left(), from.top() != to.top());
        let rx = |x: f32| if fx { w - x } else { x };
        let ry = |y: f32| if fy { h - y } else { y };
        let rp = |p: &mut [f32; 2]| *p = [rx(p[0]), ry(p[1])];
        for l in &mut self.lines {
            rp(&mut l.a);
            rp(&mut l.b);
        }
        for r in &mut self.rects {
            rp(&mut r.a);
            rp(&mut r.b);
        }
        for c in &mut self.circles {
            rp(&mut c.center);
        }
        for a in &mut self.arcs {
            rp(&mut a.center);
            // A mirror in x turns an arc's angles to 180 - a (and the sweep runs the other way), in y to -a;
            // both together turn them by 180.
            (a.start, a.end) = match (fx, fy) {
                (false, false) => (a.start, a.end),
                (true, false) => (180.0 - a.end, 180.0 - a.start),
                (false, true) => (-a.end, -a.start),
                (true, true) => (a.start + 180.0, a.end + 180.0),
            };
        }
        for c in &mut self.curves {
            c.pts.iter_mut().for_each(rp);
        }
        for t in &mut self.texts {
            t.x = rx(t.x);
            t.y = ry(t.y);
        }
        for im in &mut self.images {
            let (a, b) = (rx(im.x), rx(im.x + im.w));
            (im.x, im.w) = (a.min(b), (a - b).abs());
            let (a, b) = (ry(im.y), ry(im.y + im.h));
            (im.y, im.h) = (a.min(b), (a - b).abs());
        }
    }

    /// The border lines of the sheet and the work area (inner rectangle) for this frame style.
    pub fn border(&self) -> Border {
        let m = self.margin;
        match self.frame_style() {
            FrameStyle::None => Border {
                outer: OUTER_INSET,
                inner: m.unwrap_or(OUTER_INSET),
                draw_outer: false,
                draw_inner: false,
                zones: None,
            },
            FrameStyle::Simple => {
                let i = m.unwrap_or(OUTER_INSET);
                Border {
                    outer: i,
                    inner: i,
                    draw_outer: true,
                    draw_inner: false,
                    zones: None,
                }
            }
            FrameStyle::Double => Border {
                outer: OUTER_INSET,
                inner: m.unwrap_or(DOUBLE_INSET).max(OUTER_INSET + 4.0),
                draw_outer: true,
                draw_inner: true,
                zones: None,
            },
            FrameStyle::Zones => Border {
                outer: OUTER_INSET,
                inner: m.unwrap_or(INNER_INSET).max(OUTER_INSET + 4.0),
                draw_outer: true,
                draw_inner: true,
                zones: Some([self.zones_h.max(1), self.zones_v.max(1)]),
            },
        }
    }
}

impl Default for SheetTemplate {
    /// A 400 x 120 block with Title, Number, Revision, Date, Drawn by and Company, bottom right.
    fn default() -> Self {
        let l = |a: [f32; 2], b: [f32; 2]| TbLine { a, b, width: 0.0 };
        let t = |x: f32, y: f32, text: &str, size: f32, bold: bool| TbText {
            x,
            y,
            text: text.into(),
            size,
            bold,
            align: TbAlign::Left,
            valign: TbVAlign::Top,
        };
        SheetTemplate {
            paper: "A4".into(),
            show_zones: true,
            zones_h: 4,
            zones_v: 4,
            frame: None,
            margin: None,
            sheet_corner: TbAnchor::BottomRight,
            origin: Some(TbAnchor::BottomRight),
            size: [400.0, 120.0],
            lines: vec![
                l([400.0, 0.0], [400.0, 120.0]),
                l([400.0, 120.0], [0.0, 120.0]),
                l([400.0, 80.0], [0.0, 80.0]),
                l([400.0, 40.0], [0.0, 40.0]),
                l([200.0, 80.0], [200.0, 0.0]),
            ],
            texts: vec![
                t(395.0, 112.0, "Title", 6.0, false),
                t(395.0, 98.0, "=Title", 12.0, true),
                t(395.0, 72.0, "Number", 6.0, false),
                t(395.0, 58.0, "=SheetNumber/=SheetTotal", 9.0, false),
                t(195.0, 72.0, "Revision", 6.0, false),
                t(195.0, 58.0, "=Version", 9.0, false),
                t(395.0, 32.0, "Date", 6.0, false),
                t(395.0, 18.0, "=Date", 9.0, false),
                t(195.0, 32.0, "Drawn by", 6.0, false),
                t(195.0, 18.0, "=DrawnBy", 9.0, false),
            ],
            arcs: vec![],
            circles: vec![],
            curves: vec![],
            rects: vec![],
            images: vec![],
            params: vec![("DrawnBy".into(), String::new()), ("CompanyName".into(), String::new())],
            unit_mm: default_unit_mm(),
            snap_distance: default_snap_distance(),
            font: String::new(),
            grid_origin: GridOrigin::TopLeft,
            border_color: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_template_reads_as_before() {
        // A format 9 template: no frame, margin, anchor or shapes; lines and texts without the new fields.
        let old = r#"{"paper":"A4","show_zones":false,"zones_h":4,"zones_v":4,"size":[400.0,120.0],
            "lines":[{"a":[400.0,0.0],"b":[400.0,120.0]}],
            "texts":[{"x":395.0,"y":112.0,"text":"=Title","size":12.0,"bold":true}],"params":[]}"#;
        let t: SheetTemplate = serde_json::from_str(old).expect("reads");
        assert_eq!(t.sheet_corner, TbAnchor::BottomRight);
        assert_eq!(t.origin(), TbAnchor::BottomRight, "no origin field: the sheet corner, as before");
        assert_eq!(t.frame_style(), FrameStyle::Simple, "show_zones false = one line, as before");
        assert_eq!(
            t.border(),
            Border {
                outer: 16.0,
                inner: 16.0,
                draw_outer: true,
                draw_inner: false,
                zones: None
            }
        );
        assert_eq!(t.lines[0].width, 0.0);
        assert_eq!(t.texts[0].align, TbAlign::Left);
        assert!(t.arcs.is_empty() && t.circles.is_empty() && t.curves.is_empty() && t.rects.is_empty());
        let zoned: SheetTemplate = serde_json::from_str(r#"{"show_zones":true}"#).expect("reads");
        assert_eq!(
            zoned.border(),
            Border {
                outer: 16.0,
                inner: 32.0,
                draw_outer: true,
                draw_inner: true,
                zones: Some([4, 4])
            }
        );
    }

    #[test]
    fn frame_styles_draw_the_lines_they_name() {
        let mut t = SheetTemplate::default();
        t.frame = Some(FrameStyle::None);
        let b = t.border();
        assert!(!b.draw_outer && !b.draw_inner && b.zones.is_none());
        assert_eq!(b.inner, 16.0, "the work area still keeps the default margin");
        t.frame = Some(FrameStyle::Simple);
        let b = t.border();
        assert!(b.draw_outer && !b.draw_inner && b.zones.is_none());
        assert_eq!(b.outer, 16.0);
        t.frame = Some(FrameStyle::Double);
        let b = t.border();
        assert!(b.draw_outer && b.draw_inner && b.zones.is_none());
        assert_eq!((b.outer, b.inner), (16.0, 20.0));
        t.frame = Some(FrameStyle::Zones);
        t.zones_h = 6;
        t.zones_v = 3;
        t.margin = Some(40.0);
        let b = t.border();
        assert!(b.draw_outer && b.draw_inner);
        assert_eq!(b.zones, Some([6, 3]));
        assert_eq!(b.inner, 40.0, "a margin set in the template wins");
        // The margin never puts the inner line on the outer one.
        t.margin = Some(2.0);
        assert!(t.border().inner > t.border().outer);
    }

    #[test]
    fn shapes_have_their_points() {
        let arc = TbArc {
            center: [0.0, 0.0],
            r: 10.0,
            start: 0.0,
            end: 90.0,
            width: 0.0,
        };
        let p = arc.points();
        assert!((p[0][0] - 10.0).abs() < 1e-4 && p[0][1].abs() < 1e-4, "starts on +x");
        let last = p[p.len() - 1];
        assert!(last[0].abs() < 1e-3 && (last[1] - 10.0).abs() < 1e-3, "ends at 90 degrees");
        // A sweep from 350 to 10 degrees goes the short way, through 0.
        let wrap = TbArc {
            center: [0.0, 0.0],
            r: 1.0,
            start: 350.0,
            end: 10.0,
            width: 0.0,
        }
        .points();
        assert!(wrap.iter().all(|q| q[0] > 0.9), "the arc stays on the +x side");
        let c = TbCurve {
            pts: [[0.0, 0.0], [0.0, 10.0], [10.0, 10.0], [10.0, 0.0]],
            width: 0.0,
        }
        .points();
        assert_eq!(c[0], [0.0, 0.0]);
        assert_eq!(c[24], [10.0, 0.0]);
        assert!(c.iter().any(|q| q[1] > 7.0), "the curve bends toward its control points");
        assert_eq!(
            TbRect {
                a: [1.0, 2.0],
                b: [5.0, 6.0],
                width: 0.0
            }
            .points()
            .len(),
            4
        );
    }
}

#[cfg(test)]
mod image_tests {
    use super::*;

    #[test]
    fn base64_round_trips_any_length() {
        for n in 0..40u8 {
            let bytes: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37).wrapping_add(n)).collect();
            let s = base64_encode(&bytes);
            assert_eq!(s.len() % 4, 0);
            assert_eq!(base64_decode(&s).as_deref(), Some(&bytes[..]), "length {n}");
        }
        assert_eq!(base64_encode(b"Man"), "TWFu");
        assert_eq!(base64_decode("TWE=").as_deref(), Some(&b"Ma"[..]));
        assert!(base64_decode("%%").is_none());
    }

    #[test]
    fn a_template_keeps_its_pictures_inside_the_json() {
        let mut t = SheetTemplate::default();
        let bytes = vec![0x89u8, b'"', 0, 255, 17];
        t.images.push(TbImage {
            x: 10.0,
            y: 5.0,
            w: 40.0,
            h: 20.0,
            keep_aspect: false,
            px: [100, 50],
            name: "logo.png".into(),
            data: base64_encode(&bytes),
        });
        let json = serde_json::to_string(&t).expect("writes");
        let back: SheetTemplate = serde_json::from_str(&json).expect("reads");
        assert_eq!(back, t);
        assert_eq!(base64_decode(&back.images[0].data), Some(bytes));
        // An image without the optional fields reads with the defaults (aspect kept, size unknown).
        let bare: TbImage = serde_json::from_str(r#"{"x":1.0,"y":2.0,"w":3.0,"h":4.0,"name":"a.png","data":""}"#).expect("reads");
        assert!(bare.keep_aspect);
        assert_eq!(bare.px, [0, 0]);
    }
}

/// Look of a text on a schematic or a board (format 17): the 3 x 3 anchor (the text's point stays put and
/// the box hangs around it, as for `TbText`), colour, size, font and style. Every object keeps it as an
/// `Option<TextStyle>`: None draws the text exactly as before format 17.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    pub align: TbAlign,
    pub valign: TbVAlign,
    /// RGBA; None = the layer / sheet colour used today.
    pub color: Option<[u8; 4]>,
    /// Height in the object's own unit (schematic: sheet units of 10 mil; board: mm); None = as today.
    pub size: Option<f32>,
    /// Font family name ("" = the default proportional font; "Mono" = monospace).
    pub font: String,
    pub bold: bool,
    pub italic: bool,
    /// Alignment of the lines of a multi-line text inside its block (Left, Centre, Right). Missing in
    /// older files = Left, which is how a single line was always drawn.
    pub line_align: TbAlign,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            align: TbAlign::Left,
            valign: TbVAlign::Bottom,
            color: None,
            size: None,
            font: String::new(),
            bold: false,
            italic: false,
            line_align: TbAlign::Left,
        }
    }
}

impl TextStyle {
    /// The 3 x 3 anchor of the style, as (horizontal, vertical).
    pub fn anchor(&self) -> (TbAlign, TbVAlign) {
        (self.align, self.valign)
    }
}

/// The anchor a text uses: its style's, or `default` when it has no style (as drawn before format 17).
pub fn resolve_anchor(style: Option<&TextStyle>, default: (TbAlign, TbVAlign)) -> (TbAlign, TbVAlign) {
    style.map_or(default, TextStyle::anchor)
}

/// The box of a text of `w` x `h` (same unit as `p`) whose anchor point is `p`: the point sits at the
/// square of the 3 x 3 anchor and the box hangs around it. Coordinates grow downwards, as on the
/// schematic and the board, so `Top` puts the box below the point.
pub fn anchored_box(p: [f64; 2], w: f64, h: f64, anchor: (TbAlign, TbVAlign)) -> ([f64; 2], [f64; 2]) {
    let x0 = match anchor.0 {
        TbAlign::Left => p[0],
        TbAlign::Center => p[0] - w / 2.0,
        TbAlign::Right => p[0] - w,
    };
    let y0 = match anchor.1 {
        TbVAlign::Top => p[1],
        TbVAlign::Middle => p[1] - h / 2.0,
        TbVAlign::Bottom => p[1] - h,
    };
    ([x0, y0], [x0 + w, y0 + h])
}

#[cfg(test)]
mod text_anchor_tests {
    use super::*;

    #[test]
    fn the_nine_anchors_hang_the_box_around_the_point() {
        let p = [10.0, 20.0];
        let aligns = [TbAlign::Left, TbAlign::Center, TbAlign::Right];
        let valigns = [TbVAlign::Top, TbVAlign::Middle, TbVAlign::Bottom];
        for a in aligns {
            for v in valigns {
                let (lo, hi) = anchored_box(p, 4.0, 2.0, (a, v));
                assert_eq!(hi[0] - lo[0], 4.0);
                assert_eq!(hi[1] - lo[1], 2.0);
                // The anchor point sits in the square the anchor names: 0, 0.5 or 1 of the box.
                let fx = (p[0] - lo[0]) / 4.0;
                let fy = (p[1] - lo[1]) / 2.0;
                let want_x = match a {
                    TbAlign::Left => 0.0,
                    TbAlign::Center => 0.5,
                    TbAlign::Right => 1.0,
                };
                let want_y = match v {
                    TbVAlign::Top => 0.0,
                    TbVAlign::Middle => 0.5,
                    TbVAlign::Bottom => 1.0,
                };
                assert!((fx - want_x).abs() < 1e-9 && (fy - want_y).abs() < 1e-9, "{a:?} {v:?}: {fx} {fy}");
            }
        }
    }

    #[test]
    fn a_missing_style_resolves_to_the_default_anchor() {
        assert_eq!(resolve_anchor(None, (TbAlign::Center, TbVAlign::Middle)), (TbAlign::Center, TbVAlign::Middle));
        let s = TextStyle {
            align: TbAlign::Right,
            valign: TbVAlign::Top,
            ..TextStyle::default()
        };
        assert_eq!(resolve_anchor(Some(&s), (TbAlign::Center, TbVAlign::Middle)), (TbAlign::Right, TbVAlign::Top));
    }
}
