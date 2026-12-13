//! Gerber X2 (RS-274X with X2 attributes) writer: one file per used layer (copper, mask,
//! paste, overlay, mechanical) plus the board outline (profile). Pads are flashed with circle,
//! rectangle and obround apertures; pads at other angles and round-rectangle pads are regions
//! (G36/G37) whose corners are chords, so no aperture macros are written. Tracks are D01 draws
//! with a circular aperture of the track width; arcs are G02/G03 with G75 (multi-quadrant).
//! Fills and regions are regions; their cutouts are clear-polarity regions written after them.
//!
//! Coordinates: output x = board x, output y = board height - board y (origin at the bottom-left),
//! format 4.6 millimetres, so every integer is a whole number of nanometres.
//!
//! Plane layers (negative planes, `StackLayer::plane`) are written as a positive image of the copper:
//! the whole board is a dark region, then the negative from `board::planes::plane_negative`
//! (anti-pads, split gaps, thermal gaps, edge pullback) is a clear region on top, with its islands
//! dark again. Dark is copper. This needs no net attributes and no aperture macros, and every
//! Gerber reader paints it the same way. The X2 FileFunction ends with `,Plane`.
//!
//! Not written: keep-outs, dimensions and rooms (they are not fabrication data), and the board's
//! drilled holes (the Excellon writer owns them).

use super::stroke_font;
use crate::board::maskpaste;
use crate::board::padgeom;
use crate::board::planes;
use crate::model::*;
use crate::units::{Nm, Pt};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GerberOptions {
    /// File name prefix, e.g. the board name.
    pub prefix: String,
    /// Layers to write; empty = every layer that has something, plus the outline.
    pub layers: Vec<Layer>,
    /// Units, coordinate format, zeros, X2 and the outline layer (`Default` = as before).
    pub style: GerberStyle,
}

/// Units and coordinate format of a Gerber file. `Default` is the writer's standard: millimetres, format
/// 4.6 with leading zeros omitted, X2 attributes on, and the outline in its own Profile file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GerberStyle {
    /// Inches instead of millimetres.
    pub inch: bool,
    /// Integer digits of a coordinate.
    pub int_digits: u8,
    /// Decimal digits of a coordinate: one integer step is `10^-frac_digits` of the unit.
    pub frac_digits: u8,
    /// Trailing zeros omitted (T) instead of leading zeros (L).
    pub trailing_zeros: bool,
    /// X2 attributes (file function, polarity, object attributes).
    pub x2: bool,
    /// Layer the board outline is drawn on; None = its own Profile file.
    pub outline_layer: Option<Layer>,
}

impl Default for GerberStyle {
    fn default() -> Self {
        GerberStyle {
            inch: false,
            int_digits: 4,
            frac_digits: 6,
            trailing_zeros: false,
            x2: true,
            outline_layer: None,
        }
    }
}

impl GerberStyle {
    /// Nanometres in one unit (mm or inch).
    fn unit_nm(&self) -> f64 {
        if self.inch {
            25_400_000.0
        } else {
            NM
        }
    }

    /// Nanometres in one integer step of a coordinate.
    fn step_nm(&self) -> f64 {
        self.unit_nm() / 10f64.powi(self.frac_digits as i32)
    }

    /// A nanometre value as a coordinate integer (rounded to the step).
    fn coord(&self, nm: f64) -> i64 {
        (nm / self.step_nm()).round() as i64
    }

    /// The text of a coordinate integer: all digits, or with trailing zeros omitted (the reader pads them back).
    fn coord_text(&self, v: i64) -> String {
        let sign = if v < 0 { "-" } else { "" };
        let a = v.unsigned_abs().to_string();
        if !self.trailing_zeros {
            return format!("{sign}{a}");
        }
        let width = (self.int_digits + self.frac_digits) as usize;
        let padded = format!("{a:0>width$}");
        let t = padded.trim_end_matches('0');
        format!("{sign}{}", if t.is_empty() { "0" } else { t })
    }

    /// The `%FS` and `%MO` lines of the header.
    fn format_lines(&self) -> String {
        let z = if self.trailing_zeros { 'T' } else { 'L' };
        let (i, f) = (self.int_digits, self.frac_digits);
        let unit = if self.inch { "IN" } else { "MM" };
        format!("%FS{z}AX{i}{f}Y{i}{f}*%\n%MO{unit}*%\n")
    }
}

/// Millimetre-free coordinates: board frame (y down, as stored) in nanometres.
type P = [f64; 2];
/// Output frame in nanometres (y up).
type Q = [i64; 2];

const NM: f64 = 1_000_000.0;
/// Width of the board outline line in the profile file.
const PROFILE_WIDTH_NM: f64 = 100_000.0;
/// Stroke width of plotted text as a fraction of its height.
const TEXT_STROKE_RATIO: f64 = 0.12;

pub fn write(pcb: &Pcb, opts: &GerberOptions) -> Result<Vec<OutFile>, String> {
    write_at(pcb, opts, &stamp_now())
}

/// The current local time as an ISO 8601 stamp (CreationDate of files and job).
pub fn stamp_now() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

/// The Gerber job file `<prefix>.gbrjob` (JSON) for the files `files` written by `write`.
pub fn job_file(pcb: &Pcb, prefix: &str, files: &[OutFile]) -> OutFile {
    let value = job_value(pcb, prefix, files, &stamp_now());
    OutFile {
        name: format!("{prefix}.gbrjob"),
        bytes: serde_json::to_string_pretty(&value).unwrap_or_default().into_bytes(),
    }
}

/// The job description as JSON: header, general specs (size, layers, thickness, project),
/// design rules per layer group, the material stack-up of the board and the files with their
/// FileFunction and FilePolarity (read back from each file's own header, so they agree with it).
pub fn job_value(pcb: &Pcb, prefix: &str, files: &[OutFile], stamp: &str) -> serde_json::Value {
    use serde_json::{json, Map, Value};
    let ident = project_ident(prefix, pcb);
    // The job file's Size is the board's width and height (its bounds), not its far corner.
    let (w, h) = pcb.board_size();
    let copper = pcb.stackup.copper_layers();
    let mut groups: Vec<(&str, Vec<Layer>)> = vec![(
        "Outer copper",
        copper.iter().copied().filter(|l| matches!(l, Layer::Top | Layer::Bottom)).collect(),
    )];
    let inner: Vec<Layer> = copper.iter().copied().filter(|l| !matches!(l, Layer::Top | Layer::Bottom)).collect();
    if !inner.is_empty() {
        groups.push(("Inner copper", inner));
    }
    let design_rules: Vec<Value> = groups
        .iter()
        .map(|(group, layers)| {
            let width = rule_min(pcb, layers, |k| match k {
                RuleKind::Width { min, .. } => Some(min.0),
                _ => None,
            })
            .or((pcb.min_width.0 > 0).then_some(pcb.min_width.0));
            let clearance = rule_min(pcb, layers, |k| match k {
                RuleKind::Clearance { min } => Some(min.0),
                _ => None,
            });
            json!({
                "Layers": group,
                "MinTrackWidth": width.map(mm_f),
                "MinClearance": clearance.map(mm_f),
            })
        })
        .collect();
    let stack: Vec<Value> = pcb
        .stackup
        .layers
        .iter()
        .map(|l| {
            let kind = match l.kind {
                StackKind::Copper => "Copper",
                StackKind::Dielectric => "Dielectric",
                StackKind::SolderMask => "SolderMask",
                StackKind::Overlay => "Legend",
                StackKind::Paste => "Paste",
            };
            let mut row = Map::new();
            row.insert("Name".into(), json!(l.name));
            row.insert("Type".into(), json!(kind));
            row.insert("Thickness".into(), json!(mm_f(l.thickness.0)));
            if !l.material.is_empty() {
                row.insert("Material".into(), json!(l.material));
            }
            if l.kind == StackKind::Dielectric {
                row.insert("DielectricConstant".into(), json!(l.dk));
                if l.df > 0.0 {
                    row.insert("LossTangent".into(), json!(l.df));
                }
            }
            Value::Object(row)
        })
        .collect();
    let file_attrs: Vec<Value> = files
        .iter()
        .filter(|f| f.name.ends_with(".gbr"))
        .map(|f| {
            json!({
                "Path": f.name,
                "FileFunction": header_value(&f.bytes, "TF.FileFunction"),
                "FilePolarity": header_value(&f.bytes, "TF.FilePolarity"),
            })
        })
        .collect();
    json!({
        "Header": {
            "GenerationSoftware": {"Vendor": "PCBCraft", "Application": "PCBCraft", "Version": env!("CARGO_PKG_VERSION")},
            "CreationDate": stamp,
        },
        "GeneralSpecs": {
            "ProjectId": {"Name": ident.name, "GUID": ident.guid, "Revision": ident.revision},
            "Size": {"X": mm_f(w.0), "Y": mm_f(h.0)},
            "LayerNumber": copper.len(),
            "BoardThickness": mm_f(pcb.stackup.total_thickness().0),
        },
        "DesignRules": design_rules,
        "MaterialStackup": stack,
        "FilesAttributes": file_attrs,
    })
}

/// Smallest value of `pick` over the enabled rules whose scope covers all of `layers`, or the
/// whole board (`Scope::All`) or one of the layers (`Scope::Layer`).
fn rule_min(pcb: &Pcb, layers: &[Layer], pick: impl Fn(&RuleKind) -> Option<i64>) -> Option<i64> {
    pcb.rules
        .rules
        .iter()
        .filter(|r| r.enabled)
        .filter(|r| match &r.scope {
            Scope::All => true,
            Scope::Layer(l) => layers.contains(l),
            _ => false,
        })
        .filter_map(|r| pick(&r.kind))
        .min()
}

/// Nanometres as millimetres for JSON.
fn mm_f(nm: i64) -> f64 {
    nm as f64 / NM
}

/// Value of a header attribute (`%TF.<key>,value*%`) of a written file, `None` if absent.
fn header_value(bytes: &[u8], key: &str) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let pat = format!("%{key},");
    let start = text.find(&pat)? + pat.len();
    let rest = &text[start..];
    Some(rest[..rest.find('*')?].to_string())
}

/// The attributes of one written Gerber file, for checks: its `TF` file attributes and its
/// apertures with the `AperFunction` in force and their definitions (`ADD` text).
pub fn attributes_of(file: &OutFile) -> serde_json::Value {
    use serde_json::{json, Map, Value};
    let text = String::from_utf8_lossy(&file.bytes).into_owned();
    let mut attrs = Map::new();
    for key in [
        "TF.GenerationSoftware",
        "TF.CreationDate",
        "TF.ProjectId",
        "TF.FileFunction",
        "TF.FilePolarity",
        "TF.Part",
        "TF.SameCoordinates",
    ] {
        let name = key.trim_start_matches("TF.");
        attrs.insert(name.into(), header_value(&file.bytes, key).map_or(Value::Null, Value::from));
    }
    let mut apertures = Vec::new();
    let mut func: Option<String> = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("%TA.AperFunction,") {
            func = Some(rest.trim_end_matches("*%").to_string());
        } else if line == "%TD.AperFunction*%" {
            func = None;
        } else if let Some(rest) = line.strip_prefix("%ADD") {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let def = rest[digits.len()..].trim_end_matches("*%");
            apertures.push(json!({"D": format!("D{digits}"), "AperFunction": func, "Definition": def}));
        }
    }
    json!({"file": file.name, "attributes": Value::Object(attrs), "apertures": apertures})
}

/// File name suffix used for a layer (e.g. "-F_Cu.gbr" style is KiCad's; we use
/// "<prefix>-<LayerName>.gbr" with spaces removed). Exposed for tests and the output job.
/// `None` is the board outline: "<prefix>-Profile.gbr".
pub fn file_name(prefix: &str, layer: Option<Layer>) -> String {
    match layer {
        None => format!("{prefix}-Profile.gbr"),
        Some(l) => format!("{prefix}-{}.gbr", l.name().replace(' ', "")),
    }
}

/// The layers a Gerber export writes when none is chosen: the copper, the masks, pastes, overlays and the
/// mechanical layers (a layer without objects is left out of the export).
pub fn candidate_layers(pcb: &Pcb) -> Vec<Layer> {
    let copper = pcb.stackup.copper_layers();
    copper
        .iter()
        .copied()
        .chain([
            Layer::TopSolder,
            Layer::BottomSolder,
            Layer::TopPaste,
            Layer::BottomPaste,
            Layer::TopOverlay,
            Layer::BottomOverlay,
        ])
        .chain((1..=MAX_MECHANICAL_LAYERS).map(Layer::Mechanical))
        .chain([Layer::AssemblyTop, Layer::AssemblyBottom, Layer::RouteToolPath, Layer::BoardCutout])
        .collect()
}

/// `stamp` is the CreationDate attribute (ISO 8601); tests pass a fixed one.
fn write_at(pcb: &Pcb, opts: &GerberOptions, stamp: &str) -> Result<Vec<OutFile>, String> {
    // Y up: the files flip around the board's far corner (`y_up = max_y - y`, the bottom edge at 0),
    // the largest x and y also being the largest coordinate the format has to hold.
    let (w, h) = pcb.board_max();
    let (sw, sh) = pcb.board_size();
    if sw <= Nm::ZERO || sh <= Nm::ZERO || w <= Nm::ZERO || h <= Nm::ZERO {
        return Err("The board has no size: draw its outline first".into());
    }
    let copper = pcb.stackup.copper_layers();
    let ident = project_ident(&opts.prefix, pcb);
    let style = opts.style;
    let max_nm = 10f64.powi(style.int_digits as i32) * style.unit_nm();
    if w.0 as f64 >= max_nm || h.0 as f64 >= max_nm {
        return Err(format!(
            "The board is too large for the coordinate format {}.{} ({})",
            style.int_digits,
            style.frac_digits,
            if style.inch { "inch" } else { "mm" }
        ));
    }
    let mut layers: Vec<Layer> = Vec::new();
    if opts.layers.is_empty() {
        layers.extend(candidate_layers(pcb));
    } else {
        for l in &opts.layers {
            if !layers.contains(l) {
                layers.push(*l);
            }
        }
    }
    // The outline goes on the chosen layer (that layer's file carries it).
    if let Some(l) = style.outline_layer {
        if !layers.contains(&l) {
            layers.push(l);
        }
    }
    let mut files = Vec::new();
    for layer in layers {
        let mut out = Out::new(h.0, style);
        draw_layer(pcb, layer, &copper, &mut out);
        if style.outline_layer == Some(layer) {
            draw_profile(pcb, &mut out);
        }
        if opts.layers.is_empty() && out.objects == 0 {
            continue;
        }
        let mut function = file_function(Some(layer), &copper);
        if planes::is_plane(pcb, layer) {
            function.push_str(",Plane");
        }
        // Solder masks are negative: the image is the openings (absence of mask), see the spec's
        // FilePolarity and the Soldermask file function.
        let polarity = if matches!(layer, Layer::TopSolder | Layer::BottomSolder) {
            "Negative"
        } else {
            "Positive"
        };
        let header = file_header(stamp, &function, polarity, &ident, &style);
        files.push(OutFile {
            name: file_name(&opts.prefix, Some(layer)),
            bytes: out.finish(&header),
        });
    }
    if style.outline_layer.is_none() {
        let mut out = Out::new(h.0, style);
        draw_profile(pcb, &mut out);
        let header = file_header(stamp, &file_function(None, &copper), "Positive", &ident, &style);
        files.push(OutFile {
            name: file_name(&opts.prefix, None),
            bytes: out.finish(&header),
        });
    }
    Ok(files)
}

// ---------------------------------------------------------------- one file

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Circle(i64),
    Rect(i64, i64),
    Obround(i64, i64),
    /// Index into `Out::macros` (an aperture macro, %AM).
    Macro(usize),
}

/// Object attributes of the next graphic objects (X2 `TO`).
#[derive(Default, Clone)]
struct Attrs {
    net: Option<String>,
    comp: Option<String>,
    pad: Option<(String, String)>,
}

impl Attrs {
    fn is_empty(&self) -> bool {
        self.net.is_none() && self.comp.is_none() && self.pad.is_none()
    }
}

/// Stroke of a path: the aperture function (X2 `AperFunction`) and the width in nanometres.
#[derive(Clone, Copy)]
struct Pen<'a> {
    func: &'a str,
    width: f64,
}

/// The body of one Gerber file. Apertures are numbered D10, D11, ... in the order they are first
/// used; their definitions go in the header when the file is finished.
struct Out {
    board_h: i64,
    style: GerberStyle,
    body: String,
    aps: Vec<(String, Shape)>,
    /// Aperture macros: (name, primitive lines in millimetres, each ending in `*` and a newline).
    macros: Vec<(String, String)>,
    /// Current point in output nanometres.
    cur: Q,
    /// Graphic objects written (used to skip empty layers).
    objects: usize,
}

impl Out {
    fn new(board_h: i64, style: GerberStyle) -> Out {
        Out {
            board_h,
            style,
            body: String::new(),
            aps: Vec::new(),
            cur: [0, 0],
            objects: 0,
            macros: Vec::new(),
        }
    }

    /// Index of the aperture macro with this body, defining it on first use.
    fn macro_index(&mut self, body: String) -> usize {
        match self.macros.iter().position(|(_, b)| *b == body) {
            Some(i) => i,
            None => {
                self.macros.push((format!("PCBM{}", self.macros.len()), body));
                self.macros.len() - 1
            }
        }
    }

    /// A flash of the aperture macro `body` (see `rounded_macro`), with the aperture function `func`.
    fn flash_macro(&mut self, c: P, func: &str, body: String, a: &Attrs) {
        let i = self.macro_index(body);
        self.flash(c, func, Shape::Macro(i), a);
    }

    /// Board point to output coordinate integers (nanometres in the format's step).
    fn q(&self, p: P) -> Q {
        let y = self.board_h - p[1].round() as i64;
        [self.style.coord(p[0].round()), self.style.coord(y as f64)]
    }

    /// The `X..Y..` text of a coordinate pair.
    fn xy(&self, q: Q) -> String {
        format!("X{}Y{}", self.style.coord_text(q[0]), self.style.coord_text(q[1]))
    }

    /// Board point to output millimetres (the frame the stroke font works in).
    fn origin_mm(&self, p: P) -> [f64; 2] {
        [p[0] / NM, (self.board_h as f64 - p[1]) / NM]
    }

    fn select(&mut self, func: &str, shape: Shape) {
        let i = match self.aps.iter().position(|(f, s)| f == func && *s == shape) {
            Some(i) => i,
            None => {
                self.aps.push((func.to_string(), shape));
                self.aps.len() - 1
            }
        };
        self.body.push_str(&format!("D{}*\n", 10 + i));
    }

    fn attrs(&mut self, a: &Attrs) {
        if !self.style.x2 {
            return;
        }
        if let Some(n) = &a.net {
            self.body.push_str(&format!("%TO.N,{n}*%\n"));
        }
        if let Some(c) = &a.comp {
            self.body.push_str(&format!("%TO.C,{c}*%\n"));
        }
        if let Some((d, p)) = &a.pad {
            self.body.push_str(&format!("%TO.P,{d},{p}*%\n"));
        }
    }

    fn end_attrs(&mut self, a: &Attrs) {
        if self.style.x2 && !a.is_empty() {
            self.body.push_str("%TD*%\n");
        }
    }

    fn move_to(&mut self, p: P) {
        let q = self.q(p);
        self.cur = q;
        self.body.push_str(&format!("{}D02*\n", self.xy(q)));
    }

    /// Starts a stroked path: selects a circular aperture of the pen width and moves there.
    fn path_start(&mut self, p: P, pen: Pen) {
        self.objects += 1;
        self.select(pen.func, Shape::Circle(pen.width.round() as i64));
        self.move_to(p);
    }

    fn path_line(&mut self, p: P) {
        let q = self.q(p);
        self.cur = q;
        self.body.push_str(&format!("{}D01*\n", self.xy(q)));
    }

    /// Arc from the current point to `e` about `c`. `ccw` is the sense in board coordinates
    /// (increasing angle); the output frame flips y, so it becomes G02.
    fn path_arc(&mut self, c: P, e: P, ccw: bool) {
        let (c, e) = (self.q(c), self.q(e));
        let g = if ccw { "G02" } else { "G03" };
        let (i, j) = (c[0] - self.cur[0], c[1] - self.cur[1]);
        let (i, j) = (self.style.coord_text(i), self.style.coord_text(j));
        self.body.push_str(&format!("{g}*\n{}I{i}J{j}D01*\nG01*\n", self.xy(e)));
        self.cur = e;
    }

    fn stroke(&mut self, pts: &[P], pen: Pen, a: &Attrs) {
        if pts.len() < 2 {
            return;
        }
        self.attrs(a);
        self.path_start(pts[0], pen);
        for p in &pts[1..] {
            self.path_line(*p);
        }
        self.end_attrs(a);
    }

    fn arc(&mut self, c: P, s: P, e: P, ccw: bool, pen: Pen, a: &Attrs) {
        self.attrs(a);
        self.path_start(s, pen);
        self.path_arc(c, e, ccw);
        self.end_attrs(a);
    }

    /// A full circle as two half arcs.
    fn circle(&mut self, c: P, r: f64, pen: Pen, a: &Attrs) {
        let s = [c[0] + r, c[1]];
        let m = [c[0] - r, c[1]];
        self.arc(c, s, m, true, pen, a);
        self.arc(c, m, s, true, pen, a);
    }

    fn flash(&mut self, c: P, func: &str, shape: Shape, a: &Attrs) {
        self.objects += 1;
        self.attrs(a);
        self.select(func, shape);
        let q = self.q(c);
        self.body.push_str(&format!("{}D03*\n", self.xy(q)));
        self.end_attrs(a);
    }

    /// A filled polygon of a pad, with its X2 `AperFunction` set for the region.
    fn region_func(&mut self, pts: &[P], func: &str, a: &Attrs) {
        if pts.len() < 3 {
            return;
        }
        if self.style.x2 {
            self.body.push_str(&format!("%TA.AperFunction,{func}*%\n"));
        }
        self.region(pts, false, a);
        if self.style.x2 {
            self.body.push_str("%TD.AperFunction*%\n");
        }
    }

    /// A filled polygon (G36/G37). A clear region removes what is under it.
    fn region(&mut self, pts: &[P], clear: bool, a: &Attrs) {
        if pts.len() < 3 {
            return;
        }
        self.objects += 1;
        self.attrs(a);
        if clear {
            self.body.push_str("%LPC*%\n");
        }
        self.body.push_str("G36*\n");
        self.move_to(pts[0]);
        for p in &pts[1..] {
            self.path_line(*p);
        }
        self.path_line(pts[0]);
        self.body.push_str("G37*\n");
        if clear {
            self.body.push_str("%LPD*%\n");
        }
        self.end_attrs(a);
    }

    fn finish(self, header: &str) -> Vec<u8> {
        let mut s = String::from(header);
        let inch = self.style.inch;
        for (name, body) in &self.macros {
            s.push_str(&format!("%AM{name}*\n{body}%\n"));
        }
        for (i, (func, shape)) in self.aps.iter().enumerate() {
            let def = match shape {
                Shape::Circle(d) => format!("C,{}", len_str(*d, inch)),
                Shape::Rect(w, h) => format!("R,{}X{}", len_str(*w, inch), len_str(*h, inch)),
                Shape::Obround(w, h) => format!("O,{}X{}", len_str(*w, inch), len_str(*h, inch)),
                Shape::Macro(m) => self.macros[*m].0.clone(),
            };
            if self.style.x2 {
                s.push_str(&format!("%TA.AperFunction,{func}*%\n"));
            }
            s.push_str(&format!("%ADD{}{def}*%\n", 10 + i));
            if self.style.x2 {
                s.push_str("%TD.AperFunction*%\n");
            }
        }
        s.push_str(&self.body);
        s.push_str("M02*\n");
        s.into_bytes()
    }
}

/// Exact decimal text of a nanometre length in millimetres ("0.3", "1.27", "-0.000001").
fn mm_str(nm: i64) -> String {
    let sign = if nm < 0 { "-" } else { "" };
    let a = nm.abs();
    let (whole, frac) = (a / 1_000_000, a % 1_000_000);
    if frac == 0 {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{frac:06}").trim_end_matches('0').to_string()
    }
}

/// Text of a nanometre length in the file's unit: millimetres as `mm_str`, inches with six decimals
/// ("0.011811" for 0.3 mm).
fn len_str(nm: i64, inch: bool) -> String {
    if !inch {
        return mm_str(nm);
    }
    let s = format!("{:.6}", nm as f64 / 25_400_000.0);
    let t = s.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" {
        "0".into()
    } else {
        t.to_string()
    }
}

/// The job's project identity, the same in every file of one export: name, GUID and revision.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectIdent {
    pub name: String,
    pub guid: String,
    pub revision: String,
}

/// Project identity of a board: the prefix as name and a GUID (RFC 4122 version 4 layout) derived
/// from the name and the board size, so repeated exports of one board carry the same identity.
pub fn project_ident(prefix: &str, pcb: &Pcb) -> ProjectIdent {
    let name = clean(prefix);
    let seed = format!("{name}|{}|{}", pcb.board_w.0, pcb.board_h.0);
    let (a, b) = (fnv1a(seed.as_bytes(), 0xcbf2_9ce4_8422_2325), fnv1a(seed.as_bytes(), 0x8422_2325_cbf2_9ce4));
    let mut bytes: Vec<u8> = a.to_be_bytes().into_iter().chain(b.to_be_bytes()).collect();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let guid = format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32]);
    ProjectIdent {
        name,
        guid,
        revision: "A".into(),
    }
}

fn fnv1a(data: &[u8], seed: u64) -> u64 {
    data.iter().fold(seed, |h, b| (h ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

/// Header of one file: the generator, date, project, X2 FileFunction and FilePolarity, one part
/// per file (a single board), and the coordinate identity shared by the job.
fn file_header(stamp: &str, function: &str, polarity: &str, ident: &ProjectIdent, style: &GerberStyle) -> String {
    let x2 = if style.x2 {
        format!(
            "G04 PCBCraft Gerber X2 output*\n\
             %TF.GenerationSoftware,PCBCraft,PCBCraft,{}*%\n\
             %TF.CreationDate,{stamp}*%\n\
             %TF.ProjectId,{},{},{}*%\n\
             %TF.FileFunction,{function}*%\n\
             %TF.FilePolarity,{polarity}*%\n\
             %TF.Part,Single*%\n\
             %TF.SameCoordinates,{}*%\n",
            env!("CARGO_PKG_VERSION"),
            ident.name,
            ident.guid,
            ident.revision,
            ident.guid
        )
    } else {
        "G04 PCBCraft Gerber output*\n".to_string()
    };
    format!("{x2}{}%LPD*%\nG75*\nG01*\n", style.format_lines())
}

/// X2 FileFunction value for a layer (or the profile when `None`).
fn file_function(layer: Option<Layer>, copper: &[Layer]) -> String {
    let Some(l) = layer else { return "Profile,NP".into() };
    if let Some(idx) = copper.iter().position(|c| *c == l) {
        let side = if idx == 0 {
            "Top"
        } else if idx + 1 == copper.len() {
            "Bot"
        } else {
            "Inr"
        };
        return format!("Copper,L{},{side}", idx + 1);
    }
    match l {
        Layer::TopSolder => "Soldermask,Top".into(),
        Layer::BottomSolder => "Soldermask,Bot".into(),
        Layer::TopPaste => "Paste,Top".into(),
        Layer::BottomPaste => "Paste,Bot".into(),
        Layer::TopOverlay => "Legend,Top".into(),
        Layer::BottomOverlay => "Legend,Bot".into(),
        Layer::AssemblyTop => "AssemblyDrawing,Top".into(),
        Layer::AssemblyBottom => "AssemblyDrawing,Bot".into(),
        other => format!("Other,{}", other.name().replace(' ', "")),
    }
}

// ---------------------------------------------------------------- geometry helpers

/// Where a footprint sits: its origin, rotation and side. Local points go to board points by
/// mirroring x for a bottom-side part, then turning by the footprint rotation, then moving.
#[derive(Clone, Copy)]
struct Place {
    x: f64,
    y: f64,
    cos: f64,
    sin: f64,
    bottom: bool,
}

impl Place {
    fn of(fp: &Footprint) -> Place {
        let (sin, cos) = (fp.rot_deg as f64).to_radians().sin_cos();
        Place {
            x: fp.pos[0].0 as f64,
            y: fp.pos[1].0 as f64,
            cos,
            sin,
            bottom: fp.bottom,
        }
    }

    fn at(&self, v: P) -> P {
        let x = if self.bottom { -v[0] } else { v[0] };
        [x * self.cos - v[1] * self.sin + self.x, x * self.sin + v[1] * self.cos + self.y]
    }
}

/// Turns a vector by `deg` (the sense used by the board: +x turns towards +y).
fn rot(v: P, deg: f64) -> P {
    let (sin, cos) = deg.to_radians().sin_cos();
    [v[0] * cos - v[1] * sin, v[0] * sin + v[1] * cos]
}

fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}

fn pt_f(p: Pt) -> P {
    [p[0].0 as f64, p[1].0 as f64]
}

/// Keeps attribute and aperture text free of the characters the Gerber syntax uses.
fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if matches!(c, '*' | '%' | ',') || c.is_control() { '_' } else { c })
        .collect()
}

fn net_attrs(pcb: &Pcb, id: NetId) -> Option<String> {
    pcb.net(id).map(|n| clean(&n.name))
}

/// Which side a pad lives on, after the footprint's side is applied.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Top,
    Bottom,
    Through,
}

fn pad_side(fp: &Footprint, pad: &PadDef) -> Side {
    match pad.layers {
        PadLayers::Through => Side::Through,
        PadLayers::Top if fp.bottom => Side::Bottom,
        PadLayers::Top => Side::Top,
        PadLayers::Bottom if fp.bottom => Side::Top,
        PadLayers::Bottom => Side::Bottom,
    }
}

/// What a pad contributes to a layer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    Copper,
    Mask,
    Paste,
}

fn pad_role(layer: Layer, side: Side, pad: &PadDef, copper: bool) -> Option<Role> {
    if copper {
        let on = match side {
            Side::Through => true,
            Side::Top => layer == Layer::Top,
            Side::Bottom => layer == Layer::Bottom,
        };
        return on.then_some(Role::Copper);
    }
    match layer {
        Layer::TopSolder => (side != Side::Bottom).then_some(Role::Mask),
        Layer::BottomSolder => (side != Side::Top).then_some(Role::Mask),
        Layer::TopPaste => (side == Side::Top && pad.paste).then_some(Role::Paste),
        Layer::BottomPaste => (side == Side::Bottom && pad.paste).then_some(Role::Paste),
        _ => None,
    }
}

/// Layer a footprint graphic lands on: the same overlay or layer, swapped to the other side
/// for a bottom-side part.
fn fp_layer(fp: &Footprint, l: Layer) -> Layer {
    if fp.bottom {
        l.flipped()
    } else {
        l
    }
}

/// `Some(swap)` when the angle (degrees) is a multiple of 90: `swap` means the width and height
/// trade places. `None` for any other angle.
fn axis_swap(deg: f64) -> Option<bool> {
    let m = deg.rem_euclid(180.0);
    if m < 1e-6 || 180.0 - m < 1e-6 {
        Some(false)
    } else if (m - 90.0).abs() < 1e-6 {
        Some(true)
    } else {
        None
    }
}

// ---------------------------------------------------------------- what goes on each layer

/// Every object of `layer`, in a fixed order: footprints, tracks, vias, arcs, fills, regions,
/// lines, texts.
fn draw_layer(pcb: &Pcb, layer: Layer, copper: &[Layer], out: &mut Out) {
    if planes::is_plane(pcb, layer) {
        draw_plane(pcb, layer, out);
        return;
    }
    let is_copper = copper.contains(&layer);
    let func = if is_copper { "Conductor" } else { "NonConductor" };
    let pen = |width: f64| Pen { func, width };
    if is_copper {
        // Pours come first: their holes are clear regions, which would erase what was drawn before.
        // A pour's island may sit in another island's hole, so the larger outer rings go first.
        let mut polys: Vec<(NetId, &PourPoly)> = pcb
            .pours
            .iter()
            .filter(|p| p.layer == layer)
            .flat_map(|p| p.filled.iter().map(move |f| (p.net, f)))
            .collect();
        let outer_area = |p: &PourPoly| {
            crate::board::geom2d::area_mm2(&vec![crate::board::geom2d::Polygon {
                outer: p.outer.clone(),
                holes: vec![],
            }])
        };
        polys.sort_by(|a, b| outer_area(b.1).total_cmp(&outer_area(a.1)));
        for (net, poly) in polys {
            let a = Attrs {
                net: net_attrs(pcb, net),
                ..Attrs::default()
            };
            let outer: Vec<P> = poly.outer.iter().map(|q| pt_f(*q)).collect();
            out.region(&outer, false, &a);
            for hole in &poly.holes {
                let pts: Vec<P> = hole.iter().map(|q| pt_f(*q)).collect();
                out.region(&pts, true, &Attrs::default());
            }
        }
    }
    for (fi, fp) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(fp) else { continue };
        let place = Place::of(fp);
        for (pi, pad) in def.pads.iter().enumerate() {
            let side = pad_side(fp, pad);
            if padgeom::is_shaped(pad) {
                draw_shaped_pad(pcb, fi, pi, pad, layer, out);
            } else if let Some(role) = pad_role(layer, side, pad, is_copper) {
                draw_pad(pcb, fp, pad, side, role, place, out);
            }
        }
        for g in &def.graphics {
            if fp_layer(fp, graphic_layer(g)) == layer {
                draw_fp_graphic(g, place, pen(0.0).func, out);
            }
        }
        if fp.designator_shown(def) && !fp.designator.is_empty() {
            let overlay = if fp.bottom { Layer::BottomOverlay } else { Layer::TopOverlay };
            if overlay == layer {
                draw_designator(fp, def, out);
            }
        }
    }
    if is_copper {
        for t in pcb.tracks.iter().filter(|t| t.layer == layer) {
            let a = Attrs {
                net: net_attrs(pcb, t.net),
                ..Attrs::default()
            };
            let pts: Vec<P> = t.points.iter().map(|p| pt_f(*p)).collect();
            for seg in pts.windows(2) {
                out.stroke(seg, pen(t.width.0 as f64), &a);
            }
        }
    }
    if is_copper || layer == Layer::TopSolder || layer == Layer::BottomSolder {
        for v in &pcb.vias {
            // A via pad only on the copper its span covers; a mask opening only on a side the via
            // reaches and that is not tented.
            let open = if is_copper {
                v.on_layer(layer, &pcb.stackup)
            } else {
                match layer {
                    Layer::TopSolder => v.on_layer(Layer::Top, &pcb.stackup) && !v.tented[0],
                    _ => v.on_layer(Layer::Bottom, &pcb.stackup) && !v.tented[1],
                }
            };
            if !open {
                continue;
            }
            // Inner pads not joined to copper of the via's net are left out where unused pads are removed.
            if is_copper
                && v.remove_unused_pads
                && layer != Layer::Top
                && layer != Layer::Bottom
                && !crate::pcb_geom::props_via::connected_layers(pcb, v).contains(&layer)
            {
                continue;
            }
            let a = Attrs {
                net: net_attrs(pcb, v.net),
                ..Attrs::default()
            };
            // A mask opening only where the via is not tented on this side (`maskpaste`). Pads are the
            // size of their layer in the via's stack (`props_via::pad_dia`).
            let d = if is_copper {
                Some(crate::pcb_geom::props_via::pad_dia(&pcb.stackup, v, layer).0 as f64)
            } else {
                let side = if layer == Layer::TopSolder { Layer::Top } else { Layer::Bottom };
                maskpaste::via_mask_expansion(pcb, v, layer == Layer::BottomSolder)
                    .map(|e| crate::pcb_geom::props_via::pad_dia(&pcb.stackup, v, side).0 as f64 + 2.0 * e.0 as f64)
            };
            if let Some(d) = d {
                out.flash(pt_f(v.pos), "ViaPad", Shape::Circle(d.round() as i64), &a);
            }
        }
    }
    for arc in pcb.arcs.iter().filter(|a| a.layer == layer) {
        let a = Attrs {
            net: net_attrs(pcb, arc.net),
            ..Attrs::default()
        };
        draw_arc(
            pt_f(arc.center),
            arc.radius.0 as f64,
            arc.start_deg,
            arc.end_deg,
            pen(arc.width.0 as f64),
            &a,
            out,
        );
    }
    for f in pcb.fills.iter().filter(|f| f.layer == layer) {
        let a = Attrs {
            net: net_attrs(pcb, f.net),
            ..Attrs::default()
        };
        let (min, max) = (pt_f(f.min), pt_f(f.max));
        let c = [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0];
        let (hw, hh) = ((max[0] - min[0]) / 2.0, (max[1] - min[1]) / 2.0);
        let pts: Vec<P> = [[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh]]
            .iter()
            .map(|k| add(c, rot(*k, f.rot_deg as f64)))
            .collect();
        out.region(&pts, false, &a);
    }
    for r in pcb.regions.iter().filter(|r| r.layer == layer) {
        let a = Attrs {
            net: net_attrs(pcb, r.net),
            ..Attrs::default()
        };
        let outline: Vec<P> = r.outline.iter().map(|p| pt_f(*p)).collect();
        out.region(&outline, false, &a);
        for cut in &r.cutouts {
            let pts: Vec<P> = cut.iter().map(|p| pt_f(*p)).collect();
            out.region(&pts, true, &Attrs::default());
        }
    }
    for l in pcb.lines.iter().filter(|l| l.layer == layer) {
        out.stroke(&[pt_f(l.a), pt_f(l.b)], pen(l.width.0 as f64), &Attrs::default());
    }
    for t in pcb.texts.iter().filter(|t| t.layer == layer) {
        let text = crate::project::params::expand(&t.text, &pcb.param_scope);
        draw_text(&text, pt_f(t.pos), t.height.0 as f64, t.rot_deg as f64, pen(0.0).func, t.style.as_ref(), out);
    }
    // Graphic shapes on this layer: outlines stroked at their width, filled ones as regions. Board notes are
    // never read here: they are not fabrication data.
    // Pictures are not fabrication data: they are never exported to Gerber (they print in the PDF and SVG only).
    for g in pcb
        .graphics
        .iter()
        .filter(|g| g.layer == layer && !matches!(g.shape, BoardShapeKind::Image { .. }))
    {
        draw_graphic(g, pen(g.width.0 as f64), out);
    }
}

/// A graphic shape: a stroked outline (its width from the pen) or, when filled, a region of its outline.
fn draw_graphic(g: &BoardGraphic, pen: Pen, out: &mut Out) {
    let (pts, closed) = g.shape.outline_mm();
    let mut path: Vec<P> = pts.iter().map(|q| [q[0] * NM, q[1] * NM]).collect();
    if path.len() < 2 {
        return;
    }
    if g.shape.is_filled() {
        out.region(&path, false, &Attrs::default());
        return;
    }
    if closed {
        path.push(path[0]);
    }
    out.stroke(&path, pen, &Attrs::default());
}

/// A negative plane: the board in dark copper, the plane's negative in clear, islands of the
/// negative (copper inside a clearance) dark again. Regions are painted in file order.
fn draw_plane(pcb: &Pcb, layer: Layer, out: &mut Out) {
    let none = Attrs::default();
    for poly in crate::board::geom2d::board_shape(pcb) {
        out.region(&ring_f(&poly.outer), false, &none);
        for hole in &poly.holes {
            out.region(&ring_f(hole), true, &none);
        }
    }
    for poly in planes::plane_negative(pcb, layer) {
        out.region(&ring_f(&poly.outer), true, &none);
        for hole in &poly.holes {
            out.region(&ring_f(hole), false, &none);
        }
    }
}

fn ring_f(ring: &[Pt]) -> Vec<P> {
    ring.iter().map(|p| pt_f(*p)).collect()
}

fn graphic_layer(g: &FpGraphic) -> Layer {
    match g {
        FpGraphic::Rect { layer, .. } => *layer,
        FpGraphic::Line { layer, .. } | FpGraphic::Circle { layer, .. } | FpGraphic::Arc { layer, .. } => *layer,
    }
}

/// A pad with a custom outline or a pad stack: its shape on `layer` (`board::padgeom`) as G36/G37
/// regions, so copper, mask and paste follow the real outline on every layer.
fn draw_shaped_pad(pcb: &Pcb, fi: usize, pi: usize, pad: &PadDef, layer: Layer, out: &mut Out) {
    let fp = &pcb.footprints[fi];
    let side = pad_side(fp, pad);
    let func = if side == Side::Through { "ComponentPad" } else { "SMDPad,CuDef" };
    let a = pad_attrs(pcb, fp, pad);
    for poly in padgeom::pad_shape_on(pcb, fi, pi, layer) {
        let pts: Vec<P> = poly.outer.iter().map(|q| pt_f(*q)).collect();
        out.region_func(&pts, func, &a);
    }
}

fn draw_pad(pcb: &Pcb, fp: &Footprint, pad: &PadDef, side: Side, role: Role, place: Place, out: &mut Out) {
    // Openings grow by the resolved expansion of the pad, per side (see `board::maskpaste`).
    let grow = match role {
        Role::Copper => 0.0,
        Role::Mask => 2.0 * maskpaste::mask_expansion(pcb, fp, pad).0 as f64,
        Role::Paste => 2.0 * maskpaste::paste_expansion(pcb, fp, pad).0 as f64,
    };
    let w = pad.size[0].0 as f64 + grow;
    let h = pad.size[1].0 as f64 + grow;
    let func = if side == Side::Through { "ComponentPad" } else { "SMDPad,CuDef" };
    let a = pad_attrs(pcb, fp, pad);
    let theta = pad.rot_deg as f64;
    let center = pt_f(pad.pos);
    let c_board = place.at(center);
    // A bottom part mirrors the pad's own angle, so the total is the footprint's minus the pad's.
    let total = fp.rot_deg as f64 + if place.bottom { -theta } else { theta };
    let swap = axis_swap(total);
    match (pad.shape, swap) {
        (PadShape::Round, _) => out.flash(c_board, func, Shape::Circle(w.round() as i64), &a),
        (PadShape::Rect, Some(swap)) if pad.corner_radius.0 <= 0 => {
            let (fw, fh) = if swap { (h, w) } else { (w, h) };
            out.flash(c_board, func, Shape::Rect(fw.round() as i64, fh.round() as i64), &a);
        }
        (PadShape::Slot, Some(swap)) => {
            let (fw, fh) = if swap { (h, w) } else { (w, h) };
            out.flash(c_board, func, Shape::Obround(fw.round() as i64, fh.round() as i64), &a);
        }
        _ => {
            // Turned rectangles, ovals and round rectangles are macro flashes. The macro turns
            // counter-clockwise in the output frame (y up), the board angle turns the other way.
            // Corner radius as the model has it (`padgeom::ring`): a round rectangle's ratio of the
            // shorter side of the pad as drawn, plus the expansion; an oval is a stadium.
            let r = match pad.shape {
                PadShape::Slot => w.min(h) / 2.0,
                PadShape::Rect if pad.corner_radius.0 > 0 => pad.corner_radius.0 as f64 + grow / 2.0,
                _ => 0.0,
            };
            let body = rounded_macro(w, h, r, -total, out.style.inch);
            out.flash_macro(c_board, func, body, &a);
        }
    }
}

/// Aperture macro body for a `w` x `h` pad (nanometres) with corner radius `r`, turned `phi`
/// degrees counter-clockwise about its centre (output frame). A rectangle is one centre-line
/// primitive; a rounded rectangle (an oval when `r` is half the short side) is two overlapping
/// centre-line bands for the body and one circle per corner, all exposed (union).
fn rounded_macro(w: f64, h: f64, r: f64, phi: f64, inch: bool) -> String {
    let r = r.clamp(0.0, w.min(h) / 2.0);
    let mm = |v: f64| len_str(v.round() as i64, inch);
    let mut prims: Vec<String> = Vec::new();
    if r <= 0.0 {
        prims.push(format!("21,1,{},{},0,0,{}", mm(w), mm(h), deg_str(phi)));
    } else {
        // Bands thinner than a nanometre are left out (an oval has one band of zero width).
        if h - 2.0 * r > 0.5 {
            prims.push(format!("21,1,{},{},0,0,{}", mm(w), mm(h - 2.0 * r), deg_str(phi)));
        }
        if w - 2.0 * r > 0.5 {
            prims.push(format!("21,1,{},{},0,0,{}", mm(w - 2.0 * r), mm(h), deg_str(phi)));
        }
        for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
            let c = rot([sx * (w / 2.0 - r), sy * (h / 2.0 - r)], phi);
            prims.push(format!("1,1,{},{},{},0", mm(2.0 * r), mm(c[0]), mm(c[1])));
        }
    }
    prims.iter().map(|p| format!("{p}*\n")).collect()
}

/// A macro angle in degrees as written in an aperture macro ("30", "-45.5").
fn deg_str(deg: f64) -> String {
    let v = (deg * 1e6).round() / 1e6;
    if v == 0.0 {
        "0".into()
    } else {
        format!("{v}")
    }
}

fn pad_attrs(pcb: &Pcb, fp: &Footprint, pad: &PadDef) -> Attrs {
    let number = clean(&pad.number);
    let designator = clean(&fp.designator);
    let has_des = !fp.designator.is_empty();
    Attrs {
        net: net_attrs(pcb, pcb.pad_net(fp, &pad.number)),
        comp: has_des.then_some(designator.clone()),
        pad: has_des.then_some((designator, number)),
    }
}

fn draw_fp_graphic(g: &FpGraphic, place: Place, func: &str, out: &mut Out) {
    match g {
        FpGraphic::Rect { .. } => {
            for side in g.primitives() {
                draw_fp_graphic(&side, place, func, out);
            }
        }
        FpGraphic::Line { a, b, width, .. } => {
            let pen = Pen { func, width: width.0 as f64 };
            out.stroke(&[place.at(pt_f(*a)), place.at(pt_f(*b))], pen, &Attrs::default());
        }
        FpGraphic::Circle { c, r, width, .. } => {
            let pen = Pen { func, width: width.0 as f64 };
            out.circle(place.at(pt_f(*c)), r.0 as f64, pen, &Attrs::default());
        }
        FpGraphic::Arc {
            c,
            r,
            start_deg,
            end_deg,
            width,
            ..
        } => {
            let pen = Pen { func, width: width.0 as f64 };
            // Local angles run counter-clockwise; a mirrored part reverses that sense on the board.
            let (c, r) = (pt_f(*c), r.0 as f64);
            let ccw = !place.bottom;
            if end_deg - start_deg >= 360.0 {
                out.circle(place.at(c), r, pen, &Attrs::default());
            } else {
                let s = add(c, rot([r, 0.0], *start_deg as f64));
                let e = add(c, rot([r, 0.0], *end_deg as f64));
                out.arc(place.at(c), place.at(s), place.at(e), ccw, pen, &Attrs::default());
            }
        }
    }
}

/// A board arc in board angles (degrees, counter-clockwise, end > start).
fn draw_arc(c: P, r: f64, start_deg: f32, end_deg: f32, pen: Pen, a: &Attrs, out: &mut Out) {
    if end_deg - start_deg >= 360.0 {
        out.circle(c, r, pen, a);
        return;
    }
    let s = add(c, rot([r, 0.0], start_deg as f64));
    let e = add(c, rot([r, 0.0], end_deg as f64));
    out.arc(c, s, e, true, pen, a);
}

/// Text angle in degrees (counter-clockwise, as read on the page) normalised into (-90, 90], so that
/// text is never upside down: 180 degrees reads the right way up, a quarter turn reads bottom to top.
#[cfg(test)]
fn readable_angle(deg: f64) -> f64 {
    let a = deg.rem_euclid(180.0);
    if a > 90.0 {
        a - 180.0
    } else {
        a
    }
}

/// The footprint's designator as the 2D editor places it (`text_style::designator_plate`): its strokes in board
/// coordinates, turned by its own turn and mirrored for a bottom part, like its silkscreen.
fn draw_designator(fp: &Footprint, def: &FootprintDef, out: &mut Out) {
    let Some(d) = crate::pcb_geom::text_style::designator_plate(fp, def) else {
        return;
    };
    let width = d.height as f64 * NM * text_pen(d.style.as_ref());
    for line in crate::pcb_geom::text_style::designator_strokes_mm(&d) {
        let pts: Vec<P> = line.iter().map(|p| [p[0] * NM, p[1] * NM]).collect();
        out.stroke(&pts, Pen { func: "NonConductor", width }, &Attrs::default());
    }
}

/// Plotted text, set against `pos` by its 3 x 3 anchor (centred without a style). Glyphs are strokes of
/// `TEXT_STROKE_RATIO * height`, heavier when the text is bold, leaning when it is italic. The stroke font
/// is the only face, so the font name and the colour of a style are not plotted.
/// `rot_deg` turns the block about `pos` (board sense: clockwise on the screen, so counter-clockwise in the output
/// frame, whose y is up).
fn draw_text(text: &str, pos: P, height: f64, rot_deg: f64, func: &str, style: Option<&TextStyle>, out: &mut Out) {
    let h_mm = height / NM;
    let origin = out.origin_mm(pos);
    let frac = anchor_fraction(resolve_anchor(style, (TbAlign::Center, TbVAlign::Middle)));
    let width = height * text_pen(style);
    // Several lines are set one under the other, aligned against each other by the line alignment.
    let line_frac = match style.map_or(TbAlign::Left, |s| s.line_align) {
        TbAlign::Left => 0.0,
        TbAlign::Center => 0.5,
        TbAlign::Right => 1.0,
    };
    let (sin, cos) = (-rot_deg).to_radians().sin_cos();
    for line in stroke_font::text_block_strokes(text, h_mm, origin, frac, style_skew(style), line_frac) {
        // The font works in the output frame (y up); `stroke` takes board points (y down).
        let pts: Vec<P> = line
            .iter()
            .map(|p| {
                let (dx, dy) = (p[0] - origin[0], p[1] - origin[1]);
                let q = [origin[0] + dx * cos - dy * sin, origin[1] + dx * sin + dy * cos];
                [q[0] * NM, out.board_h as f64 - q[1] * NM]
            })
            .collect();
        out.stroke(&pts, Pen { func, width }, &Attrs::default());
    }
}

/// Where a 3 x 3 anchor sits on a text block, as fractions from its left and from its bottom edge.
/// A top anchor puts the block below the point (the output frame has y up).
pub fn anchor_fraction(a: (TbAlign, TbVAlign)) -> [f64; 2] {
    let x = match a.0 {
        TbAlign::Left => 0.0,
        TbAlign::Center => 0.5,
        TbAlign::Right => 1.0,
    };
    let y = match a.1 {
        TbVAlign::Top => 1.0,
        TbVAlign::Middle => 0.5,
        TbVAlign::Bottom => 0.0,
    };
    [x, y]
}

/// Slant of an italic text (the same as the 2D view's).
const ITALIC_LEAN: f64 = 0.2;

/// Glyph lean of a style: `ITALIC_LEAN` when italic, 0 otherwise.
pub fn style_skew(style: Option<&TextStyle>) -> f64 {
    if style.is_some_and(|s| s.italic) {
        ITALIC_LEAN
    } else {
        0.0
    }
}

/// Stroke width of a text as a factor of its height: bold text is drawn with heavier strokes.
pub fn text_pen(style: Option<&TextStyle>) -> f64 {
    if style.is_some_and(|s| s.bold) {
        TEXT_STROKE_RATIO * 1.8
    } else {
        TEXT_STROKE_RATIO
    }
}

/// The board outline: a closed polyline, or for the rectangle, four lines and four quarter arcs.
fn draw_profile(pcb: &Pcb, out: &mut Out) {
    let pen = Pen {
        func: "Profile",
        width: PROFILE_WIDTH_NM,
    };
    let none = Attrs::default();
    if let Some(poly) = &pcb.outline {
        let mut pts: Vec<P> = poly.iter().map(|p| pt_f(*p)).collect();
        if let Some(first) = pts.first().copied() {
            pts.push(first);
        }
        out.stroke(&pts, pen, &none);
        return;
    }
    // The rectangle runs from the origin: its far corner is its size.
    let (w, h) = pcb.board_max();
    let (w, h) = (w.0 as f64, h.0 as f64);
    let r = (pcb.corner.0 as f64).clamp(0.0, w.min(h) / 2.0);
    if r <= 0.0 {
        let pts = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h], [0.0, 0.0]];
        out.stroke(&pts, pen, &none);
        return;
    }
    out.attrs(&none);
    out.path_start([r, 0.0], pen);
    out.path_line([w - r, 0.0]);
    out.path_arc([w - r, r], [w, r], true);
    out.path_line([w, h - r]);
    out.path_arc([w - r, h - r], [w - r, h], true);
    out.path_line([r, h]);
    out.path_arc([r, h - r], [0.0, h - r], true);
    out.path_line([0.0, r]);
    out.path_arc([r, r], [r, 0.0], true);
    out.end_attrs(&none);
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAMP: &str = "2026-01-01T00:00:00+00:00";

    fn write_test(pcb: &Pcb, layers: Vec<Layer>) -> Vec<OutFile> {
        write_at(
            pcb,
            &GerberOptions {
                prefix: "Demo".into(),
                layers,
                ..Default::default()
            },
            STAMP,
        )
        .unwrap()
    }

    fn file<'a>(files: &'a [OutFile], name: &str) -> &'a OutFile {
        files
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no file {name}; have {:?}", files.iter().map(|f| &f.name).collect::<Vec<_>>()))
    }

    fn text_of(f: &OutFile) -> String {
        String::from_utf8(f.bytes.clone()).unwrap()
    }

    // ------------------------------------------------------------ a small Gerber reader

    /// One flash, with the aperture function and object attributes in force.
    #[derive(Debug, Clone)]
    struct GFlash {
        func: String,
        at: (i64, i64),
        attrs: Vec<String>,
        /// D code of the aperture flashed.
        ap: u32,
    }

    /// One D01 draw; `arc` is the G02/G03 code and the I/J offsets when it is an arc.
    #[derive(Debug, Clone)]
    struct GDraw {
        func: String,
        from: (i64, i64),
        to: (i64, i64),
        arc: Option<(u8, i64, i64)>,
        attrs: Vec<String>,
    }

    /// One G36/G37 region.
    #[derive(Debug, Clone)]
    struct GRegion {
        pts: Vec<(i64, i64)>,
        clear: bool,
        /// Aperture function in force when the region was opened (`TA.AperFunction`).
        func: String,
    }

    #[derive(Debug, Default)]
    struct Gbr {
        /// Attribute statements of the header (TF) and the FS/MO lines, as written.
        header: Vec<String>,
        /// D code -> (function, shape letter, dimensions in mm).
        apertures: std::collections::HashMap<u32, (String, char, Vec<f64>)>,
        /// Aperture macros by name: their primitive lines (`*` separated, mm).
        macros: std::collections::HashMap<String, Vec<String>>,
        /// D code -> macro name, for apertures defined from a macro.
        ap_macro: std::collections::HashMap<u32, String>,
        flashes: Vec<GFlash>,
        draws: Vec<GDraw>,
        regions: Vec<GRegion>,
        ended_m02: bool,
    }

    impl Gbr {
        fn parse(s: &str) -> Gbr {
            let mut g = Gbr::default();
            let mut ta = String::new();
            let mut attrs: Vec<String> = Vec::new();
            let mut cur_d = 0u32;
            let (mut x, mut y) = (0i64, 0i64);
            let (mut i, mut j) = (0i64, 0i64);
            let mut interp = 1u32;
            let mut region: Option<Vec<(i64, i64)>> = None;
            let mut region_func = String::new();
            let mut clear = false;
            let mut prev = (0i64, 0i64);
            // Aperture macros first: their bodies contain `*` and end with `%`.
            let mut s = s.to_string();
            while let Some(i) = s.find("%AM") {
                let j = i + 1 + s[i + 1..].find('%').unwrap();
                let mut parts = s[i + 3..j].split('*').filter(|p| !p.trim().is_empty());
                let name = parts.next().unwrap().to_string();
                g.macros.insert(name, parts.map(|p| p.trim().to_string()).collect());
                s.replace_range(i..=j, "");
            }
            let s = s.replace("*%", "*");
            for stmt in s.split('*') {
                let t = stmt.trim();
                if t.is_empty() || t == "%" || t.starts_with("G04") {
                    continue;
                }
                if let Some(ext) = t.strip_prefix('%') {
                    let ext = ext.trim_end_matches('%');
                    if ext.starts_with("TF.") || ext.starts_with("FS") || ext.starts_with("MO") {
                        g.header.push(ext.to_string());
                    } else if let Some(rest) = ext.strip_prefix("ADD") {
                        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                        let d: u32 = digits.parse().unwrap();
                        let name = rest[digits.len()..].split(',').next().unwrap_or("").to_string();
                        if g.macros.contains_key(&name) {
                            g.ap_macro.insert(d, name);
                            g.apertures.insert(d, (ta.clone(), 'M', vec![]));
                            continue;
                        }
                        let shape = rest[digits.len()..].chars().next().unwrap();
                        let dims: Vec<f64> = rest[digits.len() + 2..].split('X').map(|v| v.parse().unwrap()).collect();
                        g.apertures.insert(d, (ta.clone(), shape, dims));
                    } else if ext == "LPC" {
                        clear = true;
                    } else if ext == "LPD" {
                        clear = false;
                    } else if let Some(f) = ext.strip_prefix("TA.AperFunction,") {
                        ta = f.to_string();
                    } else if ext == "TD.AperFunction" {
                        ta.clear();
                    } else if let Some(a) = ext.strip_prefix("TO.") {
                        attrs.push(a.to_string());
                    } else if ext == "TD" {
                        attrs.clear();
                    }
                    continue;
                }
                // Word statement: letters followed by numbers, e.g. X1Y2I3J4D01 or G36.
                let mut letter = ' ';
                let mut num = String::new();
                let mut vals: Vec<(char, i64)> = Vec::new();
                let flush = |letter: char, num: &mut String, vals: &mut Vec<(char, i64)>| {
                    if letter != ' ' {
                        vals.push((letter, num.parse().unwrap()));
                    }
                    num.clear();
                };
                for c in t.chars() {
                    if c.is_ascii_alphabetic() {
                        flush(letter, &mut num, &mut vals);
                        letter = c;
                    } else {
                        num.push(c);
                    }
                }
                flush(letter, &mut num, &mut vals);
                let mut d: Option<i64> = None;
                for (k, v) in vals {
                    match k {
                        'G' => {
                            let v = v as u32;
                            match v {
                                36 => {
                                    region = Some(Vec::new());
                                    region_func = ta.clone();
                                }
                                37 => {
                                    if let Some(pts) = region.take() {
                                        g.regions.push(GRegion {
                                            pts,
                                            clear,
                                            func: region_func.clone(),
                                        });
                                    }
                                }
                                1 | 2 | 3 => interp = v,
                                _ => {}
                            }
                        }
                        'X' => x = v,
                        'Y' => y = v,
                        'I' => i = v,
                        'J' => j = v,
                        'D' => d = Some(v),
                        'M' => g.ended_m02 = v == 2,
                        _ => {}
                    }
                }
                let Some(d) = d else { continue };
                let cur = (x, y);
                match d {
                    1 => {
                        if let Some(pts) = region.as_mut() {
                            pts.push(cur);
                        } else {
                            let func = g.apertures.get(&cur_d).map(|a| a.0.clone()).unwrap_or_default();
                            let arc = (interp != 1).then_some((interp as u8, i, j));
                            g.draws.push(GDraw {
                                func,
                                from: prev,
                                to: cur,
                                arc,
                                attrs: attrs.clone(),
                            });
                        }
                    }
                    2 => {
                        if let Some(pts) = region.as_mut() {
                            pts.clear();
                            pts.push(cur);
                        }
                    }
                    3 => {
                        let func = g.apertures.get(&cur_d).map(|a| a.0.clone()).unwrap_or_default();
                        g.flashes.push(GFlash {
                            func,
                            at: cur,
                            attrs: attrs.clone(),
                            ap: cur_d,
                        });
                    }
                    n if n >= 10 => cur_d = n as u32,
                    _ => {}
                }
                prev = cur;
            }
            g
        }

        fn flashes_with(&self, func: &str) -> usize {
            self.flashes.iter().filter(|f| f.func == func).count()
        }

        /// Aperture shapes of a function: (shape letter, dims).
        fn shapes_of(&self, func: &str) -> Vec<(char, Vec<f64>)> {
            self.apertures.values().filter(|a| a.0 == func).map(|a| (a.1, a.2.clone())).collect()
        }

        fn has_header(&self, text: &str) -> bool {
            self.header.iter().any(|h| h == text)
        }
    }

    fn top_file(pcb: &Pcb) -> Gbr {
        let files = write_test(pcb, vec![Layer::Top]);
        Gbr::parse(&text_of(file(&files, "Demo-TopLayer.gbr")))
    }

    fn board_h_nm(pcb: &Pcb) -> i64 {
        pcb.board_max().1 .0
    }

    // ------------------------------------------------------------ tests

    #[test]
    fn custom_pad_is_a_region_with_its_aperture_function_and_parses_back() {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            ..Pcb::default()
        };
        // A triangle around the pad centre, pad rotated 90 degrees: the footprint sits at (5, 5).
        let pad = PadDef {
            number: "1".into(),
            pos: [Nm::ZERO, Nm::ZERO],
            size: [Nm::from_mm(1.0), Nm::from_mm(1.0)],
            shape: PadShape::Rect,
            hole: Nm::ZERO,
            layers: PadLayers::Top,
            rot_deg: 90.0,
            paste: true,
            custom: vec![
                [Nm::from_mm(-1.0), Nm::from_mm(-0.5)],
                [Nm::from_mm(1.0), Nm::from_mm(-0.5)],
                [Nm::ZERO, Nm::from_mm(0.5)],
            ],
            ..Default::default()
        };
        let def = FootprintDef {
            layers: Default::default(),
            name: "TRI".into(),
            prefix: "X".into(),
            pads: vec![pad],
            ..Default::default()
        };
        pcb.fp_defs.insert("TRI".into(), def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "TRI".into(),
            designator: "Q1".into(),
            comment: String::new(),
            pos: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
            rot_deg: 0.0,
            bottom: false,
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
        let files = write_test(&pcb, vec![Layer::Top]);
        let g = Gbr::parse(&text_of(file(&files, "Demo-TopLayer.gbr")));
        let regions: Vec<&GRegion> = g.regions.iter().filter(|r| r.func == "SMDPad,CuDef").collect();
        assert_eq!(regions.len(), 1, "regions: {:?}", g.regions);
        // Turned 90 degrees (x, y) -> (-y, x), then moved to (5, 5); Gerber y runs down from the top.
        let h = board_h_nm(&pcb);
        for (x, y) in [(5.5, 4.0), (5.5, 6.0), (4.5, 5.0)] {
            let want = (Nm::from_mm(x).0, h - Nm::from_mm(y).0);
            assert!(regions[0].pts.contains(&want), "{want:?} not in {:?}", regions[0].pts);
        }
        assert!(g.flashes.is_empty(), "a custom pad is a region, not a flash");
    }

    #[test]
    fn file_names_follow_the_convention() {
        assert_eq!(file_name("Demo", Some(Layer::Top)), "Demo-TopLayer.gbr");
        assert_eq!(file_name("Demo", Some(Layer::Mid(1))), "Demo-Mid-Layer1.gbr");
        assert_eq!(file_name("Demo", Some(Layer::TopSolder)), "Demo-TopSolder.gbr");
        assert_eq!(file_name("Demo", None), "Demo-Profile.gbr");
    }

    #[test]
    fn header_has_x2_attributes_units_and_format() {
        let files = write_test(&demo_pcb(), vec![Layer::Top]);
        let g = Gbr::parse(&text_of(file(&files, "Demo-TopLayer.gbr")));
        assert!(g.has_header(&format!("TF.GenerationSoftware,PCBCraft,PCBCraft,{}", env!("CARGO_PKG_VERSION"))));
        assert!(g.has_header(&format!("TF.CreationDate,{STAMP}")));
        assert!(g.has_header("TF.FileFunction,Copper,L1,Top"));
        assert!(g.has_header("TF.FilePolarity,Positive"));
        assert!(g.has_header("FSLAX46Y46"));
        assert!(g.has_header("MOMM"));
    }

    #[test]
    fn demo_top_copper_has_a_flash_per_pad_and_via() {
        let pcb = demo_pcb();
        // Demo board: 22 drilled pads (SW x4, U1, J1, H1, H2), 10 SMD pads (R1, R2, C1, C2, D1), 1 via.
        let g = top_file(&pcb);
        assert_eq!(g.flashes_with("ComponentPad"), 22);
        assert_eq!(g.flashes_with("SMDPad,CuDef"), 10);
        assert_eq!(g.flashes_with("ViaPad"), 1);
        assert_eq!(g.flashes.len(), 33);
    }

    #[test]
    fn demo_top_copper_draws_one_segment_per_track_segment() {
        let pcb = demo_pcb();
        let expected: usize = pcb.tracks.iter().filter(|t| t.layer == Layer::Top).map(|t| t.points.len() - 1).sum();
        let g = top_file(&pcb);
        let draws: Vec<&GDraw> = g.draws.iter().filter(|d| d.func == "Conductor" && d.arc.is_none()).collect();
        assert_eq!(draws.len(), expected);
        // Each segment is drawn with a circle the width of its track (0.3 mm on the demo).
        assert!(g.shapes_of("Conductor").contains(&('C', vec![0.3])));
    }

    #[test]
    fn pad_coordinates_are_board_x_and_height_minus_y() {
        // U1 (DIP-8) at (40, 24); pad 1 at (-3.81, -3.81) from its origin: board (36.19, 20.19).
        let pcb = demo_pcb();
        let g = top_file(&pcb);
        let (x, y) = (36_190_000, board_h_nm(&pcb) - 20_190_000);
        assert_eq!((x, y), (36_190_000, 43_810_000));
        let pad = g.flashes.iter().find(|f| f.at == (x, y)).expect("pad 1 of U1 is flashed at (x, h - y)");
        assert!(pad.attrs.contains(&"P,U1,1".to_string()), "attrs {:?}", pad.attrs);
    }

    #[test]
    fn outline_closes_and_every_file_ends_with_m02() {
        let pcb = demo_pcb();
        let files = write_test(&pcb, vec![]);
        for f in &files {
            let text = text_of(f);
            assert!(text.trim_end().ends_with("M02*"), "{} does not end with M02", f.name);
        }
        let profile = Gbr::parse(&text_of(file(&files, "Demo-Profile.gbr")));
        assert_eq!(profile.draws.len(), 8, "four lines and four corner arcs");
        assert_eq!(profile.draws.iter().filter(|d| d.arc.is_some()).count(), 4);
        assert_eq!(profile.draws.first().unwrap().from, profile.draws.last().unwrap().to, "outline must close");
        assert!(profile.has_header("TF.FileFunction,Profile,NP"));
        assert!(profile.ended_m02);
    }

    #[test]
    fn polygon_outline_is_a_closed_polyline() {
        let mut pcb = demo_pcb();
        pcb.set_outline(vec![
            [Nm::from_mm(0.0), Nm::from_mm(0.0)],
            [Nm::from_mm(10.0), Nm::from_mm(0.0)],
            [Nm::from_mm(5.0), Nm::from_mm(8.0)],
        ])
        .unwrap();
        let files = write_test(&pcb, vec![]);
        let profile = Gbr::parse(&text_of(file(&files, "Demo-Profile.gbr")));
        assert_eq!(profile.draws.len(), 3);
        assert_eq!(profile.draws.first().unwrap().from, profile.draws.last().unwrap().to);
        assert!(profile.draws.iter().all(|d| d.arc.is_none()));
    }

    #[test]
    fn default_layers_are_the_used_ones_plus_the_outline() {
        let files = write_test(&demo_pcb(), vec![]);
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        for want in [
            "Demo-TopLayer.gbr",
            "Demo-BottomLayer.gbr",
            "Demo-TopSolder.gbr",
            "Demo-TopPaste.gbr",
            "Demo-TopOverlay.gbr",
            "Demo-Profile.gbr",
        ] {
            assert!(names.contains(&want), "missing {want} in {names:?}");
        }
        // No bottom-side parts or paste: no such files.
        assert!(!names.contains(&"Demo-BottomPaste.gbr"));
        assert!(!names.contains(&"Demo-BottomOverlay.gbr"));
    }

    #[test]
    fn attributes_name_nets_components_pads_and_apertures() {
        let pcb = demo_pcb_with_nets();
        let files = write_test(&pcb, vec![Layer::Top, Layer::Bottom]);
        let top = Gbr::parse(&text_of(file(&files, "Demo-TopLayer.gbr")));
        let bottom = Gbr::parse(&text_of(file(&files, "Demo-BottomLayer.gbr")));
        let r1 = top
            .flashes
            .iter()
            .find(|f| f.attrs.contains(&"P,R1,1".to_string()))
            .expect("R1 pad 1 on top copper");
        assert!(r1.attrs.contains(&"N,VCC".to_string()), "{:?}", r1.attrs);
        assert!(r1.attrs.contains(&"C,R1".to_string()));
        assert!(top.flashes.iter().any(|f| f.func == "ViaPad" && f.attrs.contains(&"N,OUT".to_string())));
        assert!(top.draws.iter().any(|d| d.attrs.contains(&"N,VCC".to_string())));
        assert!(bottom.draws.iter().any(|d| d.attrs.contains(&"N,GND".to_string())));
        for func in ["SMDPad,CuDef", "ComponentPad", "ViaPad", "Conductor"] {
            assert!(top.apertures.values().any(|a| a.0 == func), "no aperture with function {func}");
        }
    }

    /// A 20 x 20 mm board with one footprint `name` at (10, 10) carrying one line on `layer`, from local (1, 0) to (2, 0).
    fn board_with_line_on(layer: Layer, bottom: bool) -> Pcb {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            ..Pcb::default()
        };
        let def = FootprintDef {
            layers: Default::default(),
            name: "LINE".into(),
            prefix: "X".into(),
            graphics: vec![FpGraphic::Line {
                layer,
                a: [Nm::from_mm(1.0), Nm::ZERO],
                b: [Nm::from_mm(2.0), Nm::ZERO],
                width: Nm::from_mm(0.2),
            }],
            ..Default::default()
        };
        pcb.fp_defs.insert("LINE".into(), def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "LINE".into(),
            designator: String::new(),
            comment: String::new(),
            pos: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            rot_deg: 0.0,
            bottom,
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
        pcb
    }

    #[test]
    fn footprint_cutout_line_goes_to_its_own_file() {
        let pcb = board_with_line_on(Layer::BoardCutout, false);
        let files = write_test(&pcb, vec![]);
        let cut = Gbr::parse(&text_of(file(&files, "Demo-BoardCutout.gbr")));
        assert_eq!(cut.draws.len(), 1);
        assert!(files.iter().all(|f| f.name != "Demo-TopOverlay.gbr"), "a cutout is not silkscreen");
    }

    #[test]
    fn footprint_copper_line_is_on_the_copper_file() {
        let pcb = board_with_line_on(Layer::Top, false);
        let files = write_test(&pcb, vec![Layer::Top]);
        let top = Gbr::parse(&text_of(file(&files, "Demo-TopLayer.gbr")));
        assert_eq!(top.draws.len(), 1);
        // A copper line on a bottom part is on the bottom copper, mirrored.
        let pcb = board_with_line_on(Layer::Top, true);
        let files = write_test(&pcb, vec![Layer::Bottom]);
        assert_eq!(Gbr::parse(&text_of(file(&files, "Demo-BottomLayer.gbr"))).draws.len(), 1);
    }

    #[test]
    fn bottom_side_silk_is_mirrored() {
        // A 20 x 20 mm board with one footprint at (10, 10): a silk line from local (1, 0) to (2, 0).
        let mut pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            ..Pcb::default()
        };
        let def = FootprintDef {
            layers: Default::default(),
            name: "SILK".into(),
            description: String::new(),
            prefix: "X".into(),
            pads: vec![],
            graphics: vec![FpGraphic::Line {
                layer: Layer::TopOverlay,
                a: [Nm::from_mm(1.0), Nm::ZERO],
                b: [Nm::from_mm(2.0), Nm::ZERO],
                width: Nm::from_mm(0.2),
            }],
            courtyard: [[Nm::ZERO, Nm::ZERO], [Nm::ZERO, Nm::ZERO]],
            npth: vec![],
            bodies: vec![],
            show_designator: false,
            ..Default::default()
        };
        pcb.fp_defs.insert("SILK".into(), def);
        let fp = |bottom: bool| Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "SILK".into(),
            designator: String::new(),
            comment: String::new(),
            pos: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            rot_deg: 0.0,
            bottom,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        };
        pcb.footprints.push(fp(true));
        let files = write_test(&pcb, vec![]);
        assert!(
            files.iter().all(|f| f.name != "Demo-TopOverlay.gbr"),
            "silk of a bottom part must not be on the top overlay"
        );
        let bottom = Gbr::parse(&text_of(file(&files, "Demo-BottomOverlay.gbr")));
        assert_eq!(bottom.draws.len(), 1);
        // Mirrored: local x 1..2 becomes board x 9..8; output y = 20 - 10 = 10.
        assert_eq!(bottom.draws[0].from, (9_000_000, 10_000_000));
        assert_eq!(bottom.draws[0].to, (8_000_000, 10_000_000));

        // The same part on the top side is not mirrored.
        pcb.footprints[0] = fp(false);
        let files = write_test(&pcb, vec![]);
        let top = Gbr::parse(&text_of(file(&files, "Demo-TopOverlay.gbr")));
        assert_eq!(top.draws[0].from, (11_000_000, 10_000_000));
        assert_eq!(top.draws[0].to, (12_000_000, 10_000_000));
    }

    #[test]
    fn rotated_pads_are_macro_flashes_and_quarter_turns_swap_the_aperture() {
        // RES-0603 pads are 0.9 x 0.95 mm.
        let mut pcb = demo_pcb();
        pcb.footprints.clear();
        pcb.tracks.clear();
        pcb.vias.clear();
        pcb.texts.clear();
        pcb.ensure_defs();
        let res = |rot: f32| Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "RES-0603".into(),
            designator: "R9".into(),
            comment: String::new(),
            pos: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            rot_deg: rot,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        };
        pcb.footprints.push(res(90.0));
        let g = top_file(&pcb);
        assert!(
            g.shapes_of("SMDPad,CuDef").contains(&('R', vec![0.95, 0.9])),
            "{:?}",
            g.shapes_of("SMDPad,CuDef")
        );
        assert!(g.regions.is_empty());

        pcb.footprints[0] = res(45.0);
        let g = top_file(&pcb);
        assert!(g.regions.is_empty(), "a turned rectangle is a macro flash, not a region");
        assert_eq!(g.flashes_with("SMDPad,CuDef"), 2);
        assert_eq!(g.ap_macro.len(), 1, "one macro aperture for the turned pads");
    }

    #[test]
    fn mask_is_grown_by_the_expansion_and_paste_is_smd_only() {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            ..Pcb::default()
        };
        let pad = |number: &str, layers: PadLayers, shape: PadShape, paste: bool| PadDef {
            number: number.into(),
            pos: [Nm::ZERO, Nm::ZERO],
            size: [Nm::from_mm(1.0), Nm::from_mm(1.0)],
            shape,
            hole: if layers == PadLayers::Through { Nm::from_mm(0.6) } else { Nm::ZERO },
            layers,
            rot_deg: 0.0,
            paste,
            mask_expansion: Nm::from_mm(0.05),
            ..Default::default()
        };
        let def = FootprintDef {
            layers: Default::default(),
            name: "PADS".into(),
            description: String::new(),
            prefix: "X".into(),
            pads: vec![
                pad("1", PadLayers::Top, PadShape::Rect, true),
                pad("2", PadLayers::Through, PadShape::Round, false),
            ],
            graphics: vec![],
            courtyard: [[Nm::ZERO, Nm::ZERO], [Nm::ZERO, Nm::ZERO]],
            npth: vec![],
            bodies: vec![],
            show_designator: false,
            ..Default::default()
        };
        pcb.fp_defs.insert("PADS".into(), def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "PADS".into(),
            designator: "Q1".into(),
            comment: String::new(),
            pos: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            rot_deg: 0.0,
            bottom: false,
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
        let files = write_test(&pcb, vec![Layer::TopSolder, Layer::TopPaste]);
        let mask = Gbr::parse(&text_of(file(&files, "Demo-TopSolder.gbr")));
        let paste = Gbr::parse(&text_of(file(&files, "Demo-TopPaste.gbr")));
        // SMD pad: 1.0 + 2 * 0.05 = 1.1 mm square; the round through pad: 1.1 mm circle.
        assert_eq!(mask.flashes.len(), 2);
        assert!(mask.shapes_of("SMDPad,CuDef").contains(&('R', vec![1.1, 1.1])));
        assert!(mask.shapes_of("ComponentPad").contains(&('C', vec![1.1])));
        // Paste: the SMD pad only, at its own size.
        assert_eq!(paste.flashes.len(), 1);
        assert!(paste.shapes_of("SMDPad,CuDef").contains(&('R', vec![1.0, 1.0])));
    }

    #[test]
    fn copper_cutouts_are_clear_regions_after_the_outline() {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            ..Pcb::default()
        };
        let sq = |x0: f64, y0: f64, s: f64| {
            vec![
                [Nm::from_mm(x0), Nm::from_mm(y0)],
                [Nm::from_mm(x0 + s), Nm::from_mm(y0)],
                [Nm::from_mm(x0 + s), Nm::from_mm(y0 + s)],
                [Nm::from_mm(x0), Nm::from_mm(y0 + s)],
            ]
        };
        pcb.regions.push(Region {
            locked: false,
            layer: Layer::Top,
            net: NetId::NONE,
            outline: sq(0.0, 0.0, 10.0),
            cutouts: vec![sq(4.0, 4.0, 2.0)],
            generated: None,
        });
        let g = top_file(&pcb);
        assert_eq!(g.regions.len(), 2);
        assert!(!g.regions[0].clear);
        assert!(g.regions[1].clear, "the cutout is a clear region");
        assert_eq!(g.regions[1].pts.len(), 5, "closed contour repeats its first point");
    }

    #[test]
    fn pours_are_regions_with_clear_holes_written_before_the_other_copper() {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            ..Pcb::default()
        };
        let sq = |x0: f64, y0: f64, s: f64| {
            vec![
                [Nm::from_mm(x0), Nm::from_mm(y0)],
                [Nm::from_mm(x0 + s), Nm::from_mm(y0)],
                [Nm::from_mm(x0 + s), Nm::from_mm(y0 + s)],
                [Nm::from_mm(x0), Nm::from_mm(y0 + s)],
            ]
        };
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![[Nm::from_mm(1.0), Nm::from_mm(1.0)], [Nm::from_mm(19.0), Nm::from_mm(1.0)]],
            net: NetId::NONE,
        });
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND".into(),
            layer: Layer::Top,
            net: NetId::NONE,
            outline: sq(0.0, 0.0, 20.0),
            priority: 0,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: vec![PourPoly {
                outer: sq(1.0, 1.0, 18.0),
                holes: vec![sq(8.0, 8.0, 2.0)],
            }],
        });
        let g = top_file(&pcb);
        assert_eq!(g.regions.len(), 2, "the pour's outline and its hole");
        assert!(!g.regions[0].clear, "the copper comes first");
        assert!(g.regions[1].clear, "the hole is a clear region");
        // The track is drawn after the pour, so the hole cannot erase it.
        assert_eq!(g.draws.len(), 1);
    }

    #[test]
    fn arcs_are_g02_with_centre_offsets() {
        // Board 20 mm high: centre (10, 10), radius 2, from 0 to 180 degrees (counter-clockwise on the board).
        let mut pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            ..Pcb::default()
        };
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Top,
            net: NetId::NONE,
            center: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            radius: Nm::from_mm(2.0),
            start_deg: 0.0,
            end_deg: 180.0,
            width: Nm::from_mm(0.2),
        });
        let g = top_file(&pcb);
        assert_eq!(g.draws.len(), 1);
        let d = &g.draws[0];
        assert_eq!(d.from, (12_000_000, 10_000_000));
        assert_eq!(d.to, (8_000_000, 10_000_000));
        assert_eq!(d.arc, Some((2, -2_000_000, 0)), "G02 with I = centre - start in output frame");
        assert!(text_of(&write_test(&pcb, vec![Layer::Top])[0]).contains("G75*"));
    }

    #[test]
    fn full_circle_becomes_two_arcs() {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            ..Pcb::default()
        };
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Top,
            net: NetId::NONE,
            center: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            radius: Nm::from_mm(2.0),
            start_deg: 0.0,
            end_deg: 360.0,
            width: Nm::from_mm(0.2),
        });
        let g = top_file(&pcb);
        assert_eq!(g.draws.iter().filter(|d| d.arc.is_some()).count(), 2);
    }

    #[test]
    fn overlay_has_board_text_and_designators_but_no_copper() {
        let files = write_test(&demo_pcb(), vec![Layer::TopOverlay]);
        let g = Gbr::parse(&text_of(file(&files, "Demo-TopOverlay.gbr")));
        assert!(g.draws.len() > 100, "text strokes and footprint silk, got {}", g.draws.len());
        assert!(g.draws.iter().all(|d| d.func == "NonConductor"));
        assert!(g.flashes.is_empty());
    }

    #[test]
    fn designator_text_is_never_upside_down() {
        assert_eq!(readable_angle(0.0), 0.0);
        assert_eq!(readable_angle(180.0), 0.0);
        assert_eq!(readable_angle(-180.0), 0.0);
        assert_eq!(readable_angle(-90.0), 90.0);
        assert_eq!(readable_angle(270.0), 90.0);
        assert_eq!(readable_angle(45.0), 45.0);
        assert_eq!(readable_angle(135.0), -45.0);
        // A symmetric courtyard: the designator of a part turned by 180 degrees is the same stroke set
        // as the unturned one's (its text is upright in both), while a quarter turn differs.
        let strokes = |rot: f32| {
            let def = FootprintDef {
                layers: Default::default(),
                name: "BOX".into(),
                description: String::new(),
                prefix: "J".into(),
                pads: vec![],
                graphics: vec![],
                courtyard: [[Nm::from_mm(-2.0), Nm::from_mm(-1.0)], [Nm::from_mm(2.0), Nm::from_mm(1.0)]],
                npth: vec![],
                bodies: vec![],
                show_designator: true,
                ..Default::default()
            };
            let mut pcb = Pcb {
                board_w: Nm::from_mm(20.0),
                board_h: Nm::from_mm(20.0),
                ..Pcb::default()
            };
            pcb.fp_defs.insert("BOX".into(), def);
            pcb.footprints.push(Footprint {
                pad_connect: vec![],
                pad_classes: vec![],
                uid: 0,
                footprint: "BOX".into(),
                designator: "J1".into(),
                comment: String::new(),
                pos: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
                rot_deg: rot,
                bottom: false,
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
            let files = write_test(&pcb, vec![Layer::TopOverlay]);
            let g = Gbr::parse(&text_of(file(&files, "Demo-TopOverlay.gbr")));
            let mut v: Vec<((i64, i64), (i64, i64))> = g.draws.iter().map(|d| (d.from, d.to)).collect();
            v.sort();
            v
        };
        let upright = strokes(0.0);
        assert!(!upright.is_empty());
        assert_eq!(strokes(180.0), upright, "a half turn keeps the text upright");
        assert_ne!(strokes(90.0), upright, "a quarter turn turns the text");
    }

    #[test]
    fn empty_board_is_an_error() {
        let opts = GerberOptions {
            prefix: "Demo".into(),
            layers: vec![],
            ..Default::default()
        };
        let empty = Pcb {
            board_w: Nm::ZERO,
            board_h: Nm::ZERO,
            ..Pcb::default()
        };
        assert!(write(&empty, &opts).is_err());
    }

    #[test]
    fn board_text_with_a_parameter_is_written_as_its_value() {
        // "[Customer]" with Customer = ACME in the board's scope draws exactly what the text "ACME" draws.
        let board = |text: &str, scope: &[(&str, &str)]| {
            let mut pcb = Pcb {
                board_w: Nm::from_mm(40.0),
                board_h: Nm::from_mm(10.0),
                ..Pcb::default()
            };
            pcb.texts.push(PcbText {
                locked: false,
                rot_deg: 0.0,
                layer: Layer::TopOverlay,
                pos: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
                text: text.into(),
                height: Nm::from_mm(1.0),
                style: None,
            });
            let mut s = crate::project::params::ParamScope::default();
            for (k, v) in scope {
                s.push(k, v);
            }
            pcb.param_scope = s;
            // The creation stamp of the file header is the only part that can differ between two writes.
            let body = text_of(&write_test(&pcb, vec![Layer::TopOverlay])[0]);
            body.lines().filter(|l| !l.contains("CreationDate")).collect::<Vec<_>>().join("\n")
        };
        let expanded = board("[Customer]", &[("Customer", "ACME")]);
        assert_eq!(expanded, board("ACME", &[]), "the parameter's value is the text written");
        assert_ne!(expanded, board("[Nobody]", &[("Customer", "ACME")]), "an unknown name is drawn as written");
        assert_ne!(board("[Nobody]", &[]), board("ACME", &[]), "without a scope the name is not expanded");
    }

    #[test]
    fn text_is_written_with_stroke_font_geometry() {
        // A single 1 mm text at (5, 5) on the top overlay of a 10 mm board: the strokes stay near the anchor.
        let mut pcb = Pcb {
            board_w: Nm::from_mm(10.0),
            board_h: Nm::from_mm(10.0),
            ..Pcb::default()
        };
        pcb.texts.push(PcbText {
            locked: false,
            rot_deg: 0.0,
            layer: Layer::TopOverlay,
            pos: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
            text: "A".into(),
            height: Nm::from_mm(1.0),
            style: None,
        });
        let g = Gbr::parse(&text_of(&write_test(&pcb, vec![Layer::TopOverlay])[0]));
        assert!(!g.draws.is_empty());
        for d in &g.draws {
            for (x, y) in [d.from, d.to] {
                assert!(
                    (4_000_000..=6_000_000).contains(&x) && (4_000_000..=6_000_000).contains(&y),
                    "({x}, {y}) far from the anchor"
                );
            }
        }
    }

    #[test]
    fn a_text_with_an_anchor_is_written_from_that_anchor() {
        // "AB" 1 mm high at (5, 5) on a 10 mm board, anchored at its bottom left corner: the text lies up and
        // to the right of the point (the Gerber frame has y up, the board's y is flipped).
        let mut pcb = Pcb {
            board_w: Nm::from_mm(10.0),
            board_h: Nm::from_mm(10.0),
            ..Pcb::default()
        };
        let style = TextStyle {
            align: TbAlign::Left,
            valign: TbVAlign::Bottom,
            ..TextStyle::default()
        };
        pcb.texts.push(PcbText {
            locked: false,
            rot_deg: 0.0,
            layer: Layer::TopOverlay,
            pos: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
            text: "AB".into(),
            height: Nm::from_mm(1.0),
            style: Some(style),
        });
        let g = Gbr::parse(&text_of(&write_test(&pcb, vec![Layer::TopOverlay])[0]));
        assert!(!g.draws.is_empty());
        for d in &g.draws {
            for (x, y) in [d.from, d.to] {
                assert!(
                    (4_990_000..=6_500_000).contains(&x) && (4_990_000..=6_200_000).contains(&y),
                    "({x}, {y}) is not up and right of the anchor"
                );
            }
        }
    }

    /// The box (mm) of the silk strokes of a board's top overlay.
    fn silk_box_mm(pcb: &Pcb) -> (f64, f64) {
        let g = Gbr::parse(&text_of(&write_test(pcb, vec![Layer::TopOverlay])[0]));
        assert!(!g.draws.is_empty());
        let pts: Vec<(i64, i64)> = g.draws.iter().flat_map(|d| [d.from, d.to]).collect();
        let (x0, x1) = (pts.iter().map(|p| p.0).min().unwrap(), pts.iter().map(|p| p.0).max().unwrap());
        let (y0, y1) = (pts.iter().map(|p| p.1).min().unwrap(), pts.iter().map(|p| p.1).max().unwrap());
        ((x1 - x0) as f64 / 1e6, (y1 - y0) as f64 / 1e6)
    }

    #[test]
    fn the_gerber_of_a_string_turned_90_degrees_has_the_turned_stroke_box() {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(60.0),
            board_h: Nm::from_mm(40.0),
            ..Pcb::default()
        };
        pcb.texts.push(PcbText {
            locked: false,
            rot_deg: 0.0,
            layer: Layer::TopOverlay,
            pos: [Nm::from_mm(30.0), Nm::from_mm(20.0)],
            text: "ABCDEF".into(),
            height: Nm::from_mm(2.0),
            style: None,
        });
        let (w0, h0) = silk_box_mm(&pcb);
        assert!(w0 > 2.0 * h0, "an upright line of six letters is wide: {w0} x {h0}");
        pcb.texts[0].rot_deg = 90.0;
        let (w1, h1) = silk_box_mm(&pcb);
        assert!(
            (w1 - h0).abs() < 2e-3 && (h1 - w0).abs() < 2e-3,
            "a quarter turn swaps the box: {w0} x {h0} -> {w1} x {h1}"
        );
        // The centred string turns about its point: the box stays centred on it.
        let g = Gbr::parse(&text_of(&write_test(&pcb, vec![Layer::TopOverlay])[0]));
        let xs: Vec<i64> = g.draws.iter().flat_map(|d| [d.from.0, d.to.0]).collect();
        let mid = (xs.iter().min().unwrap() + xs.iter().max().unwrap()) as f64 / 2e6;
        assert!((mid - 30.0).abs() < 0.05, "centred on x = 30 mm: {mid}");
    }

    #[test]
    fn a_top_right_anchor_hangs_the_text_left_and_below() {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(10.0),
            board_h: Nm::from_mm(10.0),
            ..Pcb::default()
        };
        let style = TextStyle {
            align: TbAlign::Right,
            valign: TbVAlign::Top,
            ..TextStyle::default()
        };
        pcb.texts.push(PcbText {
            locked: false,
            rot_deg: 0.0,
            layer: Layer::TopOverlay,
            pos: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
            text: "AB".into(),
            height: Nm::from_mm(1.0),
            style: Some(style),
        });
        let g = Gbr::parse(&text_of(&write_test(&pcb, vec![Layer::TopOverlay])[0]));
        for d in &g.draws {
            for (x, y) in [d.from, d.to] {
                assert!(
                    (3_500_000..=5_010_000).contains(&x) && (3_500_000..=5_010_000).contains(&y),
                    "({x}, {y}) is not left and below the anchor"
                );
            }
        }
    }

    #[test]
    fn file_list_for_explicit_layers_keeps_the_order_and_adds_the_profile() {
        let files = write_test(&demo_pcb(), vec![Layer::Bottom, Layer::Top]);
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Demo-BottomLayer.gbr", "Demo-TopLayer.gbr", "Demo-Profile.gbr"]);
    }

    #[test]
    fn mm_strings_are_exact() {
        assert_eq!(mm_str(300_000), "0.3");
        assert_eq!(mm_str(1_270_000), "1.27");
        assert_eq!(mm_str(-1), "-0.000001");
        assert_eq!(mm_str(2_000_000), "2");
    }

    #[test]
    fn reader_sees_the_clear_polarity_and_flash_attributes() {
        let g = Gbr::parse("%TO.C,R1*%\nX1Y2D03*\n%TD*%\n%LPC*%\nG36*\nX0Y0D02*\nX1Y0D01*\nX1Y1D01*\nX0Y0D01*\nG37*\n%LPD*%\nM02*\n");
        assert_eq!(g.flashes.len(), 1);
        assert_eq!(g.flashes[0].attrs, vec!["C,R1".to_string()]);
        assert_eq!(g.regions.len(), 1);
        assert!(g.regions[0].clear);
        assert!(g.ended_m02);
    }

    // ------------------------------------------------------------ negative planes

    /// A 40 x 30 mm, four-layer board whose Mid-Layer 1 is a GND plane, with an optional through
    /// pad (1.6 mm copper, 0.8 mm hole) of `net` at (20, 15).
    fn plane_board(pad_net: Option<NetId>) -> Pcb {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(40.0),
            board_h: Nm::from_mm(30.0),
            corner: Nm::ZERO,
            stackup: Stackup::with_copper_layers(4),
            ..Pcb::default()
        };
        for (id, name) in [(1u32, "GND"), (2, "SIG")] {
            pcb.nets.push(Net {
                classes: vec![],
                id: NetId(id),
                name: name.into(),
                class: NetClass::DEFAULT.into(),
                color: None,
            });
        }
        let row = pcb.stackup.layers.iter_mut().find(|r| r.layer == Some(Layer::Mid(1))).unwrap();
        row.plane = true;
        row.plane_net = NetId(1);
        if let Some(net) = pad_net {
            let mm = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
            let def = FootprintDef {
                layers: Default::default(),
                name: "TH".into(),
                prefix: "TH".into(),
                pads: vec![PadDef {
                    number: "1".into(),
                    pos: mm(0.0, 0.0),
                    size: [Nm::from_mm(1.6), Nm::from_mm(1.6)],
                    shape: PadShape::Round,
                    hole: Nm::from_mm(0.8),
                    layers: PadLayers::Through,
                    ..Default::default()
                }],
                courtyard: [mm(-1.0, -1.0), mm(1.0, 1.0)],
                show_designator: false,
                ..Default::default()
            };
            pcb.fp_defs.insert("TH".into(), def);
            pcb.footprints.push(Footprint {
                pad_connect: vec![],
                pad_classes: vec![],
                uid: 0,
                footprint: "TH".into(),
                designator: "TH1".into(),
                comment: String::new(),
                pos: mm(20.0, 15.0),
                rot_deg: 0.0,
                bottom: false,
                component: String::new(),
                locked: false,
                pad_nets: vec![("1".into(), net)],
                sch_uid: 0,
                designator_style: None,
                designator_offset: None,
                designator_rot: 0.0,
                show_designator: None,
                hide_comment: false,
            });
        }
        pcb
    }

    /// Paints the regions of a file in order (dark sets, clear erases) and says whether the point
    /// (board millimetres, y up) ends up dark. Regions are rings in the output frame (y down from the top).
    fn dark_at(g: &Gbr, board_h_mm: f64, x_mm: f64, y_mm: f64) -> bool {
        let p = (x_mm * 1e6, (board_h_mm - y_mm) * 1e6);
        let mut dark = false;
        for r in &g.regions {
            let mut inside = false;
            let n = r.pts.len();
            for i in 0..n {
                let (a, b) = (r.pts[i], r.pts[(i + 1) % n]);
                let (ax, ay, bx, by) = (a.0 as f64, a.1 as f64, b.0 as f64, b.1 as f64);
                if (ay > p.1) != (by > p.1) && p.0 < (bx - ax) * (p.1 - ay) / (by - ay) + ax {
                    inside = !inside;
                }
            }
            if inside {
                dark = !r.clear;
            }
        }
        dark
    }

    #[test]
    fn plane_file_is_a_dark_board_with_clear_clearances() {
        let pcb = plane_board(Some(NetId(2)));
        let files = write_test(&pcb, vec![Layer::Mid(1)]);
        let text = text_of(file(&files, "Demo-Mid-Layer1.gbr"));
        let g = Gbr::parse(&text);
        assert!(g.has_header("TF.FileFunction,Copper,L2,Inr,Plane"), "{:?}", g.header);
        assert!(g.has_header("TF.FilePolarity,Positive"));
        assert!(g.flashes.is_empty() && g.draws.is_empty(), "the plane is regions only");
        assert!(g.ended_m02);
        // Copper of the plane, the pullback edge, and the hole of the pad (anti-pad around it).
        assert!(dark_at(&g, 30.0, 5.0, 5.0), "plane copper is dark");
        assert!(!dark_at(&g, 30.0, 0.2, 15.0), "edge pullback is clear");
        assert!(!dark_at(&g, 30.0, 20.0, 15.0), "the hole is clear");
        assert!(!dark_at(&g, 30.0, 21.2, 15.0), "inside the 0.5 mm anti-pad");
        assert!(dark_at(&g, 30.0, 21.6, 15.0), "outside the anti-pad");
        assert!(g.regions.iter().any(|r| r.clear), "the negative is written clear");
    }

    #[test]
    fn plane_file_of_same_net_pad_has_four_spokes() {
        let pcb = plane_board(Some(NetId(1)));
        let files = write_test(&pcb, vec![Layer::Mid(1)]);
        let g = Gbr::parse(&text_of(file(&files, "Demo-Mid-Layer1.gbr")));
        // Spokes on the axes, clear between them at 45 degrees (ring from 0.8 to 1.35 mm).
        assert!(dark_at(&g, 30.0, 21.1, 15.0));
        assert!(dark_at(&g, 30.0, 20.0, 16.1));
        assert!(!dark_at(
            &g,
            30.0,
            20.0 + 1.1 * std::f64::consts::FRAC_1_SQRT_2,
            15.0 + 1.1 * std::f64::consts::FRAC_1_SQRT_2
        ));
        assert!(!dark_at(
            &g,
            30.0,
            20.0 - 1.1 * std::f64::consts::FRAC_1_SQRT_2,
            15.0 - 1.1 * std::f64::consts::FRAC_1_SQRT_2
        ));
    }

    #[test]
    fn plane_file_without_holes_is_the_board_and_its_pullback() {
        let pcb = plane_board(None);
        let files = write_test(&pcb, vec![Layer::Mid(1)]);
        let g = Gbr::parse(&text_of(file(&files, "Demo-Mid-Layer1.gbr")));
        assert!(dark_at(&g, 30.0, 20.0, 15.0));
        assert!(!dark_at(&g, 30.0, 39.8, 15.0), "pullback at the right edge");
        assert!(!dark_at(&g, 30.0, 45.0, 15.0), "outside the board");
    }

    // ------------------------------------------------------------ aperture macros, attributes, job

    /// A primitive of an aperture macro, as the test reader evaluates it (mm, flash origin).
    #[derive(Debug, Clone, Copy)]
    enum GPrim {
        Circle {
            d: f64,
            x: f64,
            y: f64,
        },
        /// Centre-line rectangle: centre (x, y) before the primitive turns about the origin by `rot`.
        Rect {
            w: f64,
            h: f64,
            x: f64,
            y: f64,
            rot: f64,
        },
    }

    fn parse_prim(s: &str) -> GPrim {
        let fields: Vec<&str> = s.split(',').collect();
        let v: Vec<f64> = fields[1..].iter().map(|x| x.parse().unwrap()).collect();
        match fields[0] {
            "1" => GPrim::Circle { d: v[1], x: v[2], y: v[3] },
            "21" => GPrim::Rect {
                w: v[1],
                h: v[2],
                x: v[3],
                y: v[4],
                rot: v[5],
            },
            other => panic!("primitive {other} is not evaluated by the test reader"),
        }
    }

    fn prim_contains(p: [f64; 2], prim: GPrim) -> bool {
        match prim {
            GPrim::Circle { d, x, y } => (p[0] - x).hypot(p[1] - y) <= d / 2.0,
            GPrim::Rect { w, h, x, y, rot } => {
                // Undo the turn of the primitive, then test the unturned rectangle.
                let (sin, cos) = (-rot).to_radians().sin_cos();
                let q = [p[0] * cos - p[1] * sin, p[0] * sin + p[1] * cos];
                (q[0] - x).abs() <= w / 2.0 && (q[1] - y).abs() <= h / 2.0
            }
        }
    }

    /// The primitives a flash paints: its macro, or the standard aperture at the origin.
    fn flash_prims(g: &Gbr, f: &GFlash) -> Vec<GPrim> {
        if let Some(name) = g.ap_macro.get(&f.ap) {
            return g.macros[name].iter().map(|p| parse_prim(p)).collect();
        }
        let (_, shape, dims) = &g.apertures[&f.ap];
        match shape {
            'C' => vec![GPrim::Circle { d: dims[0], x: 0.0, y: 0.0 }],
            'R' => vec![GPrim::Rect {
                w: dims[0],
                h: dims[1],
                x: 0.0,
                y: 0.0,
                rot: 0.0,
            }],
            other => panic!("aperture shape {other} is not evaluated by the test reader"),
        }
    }

    /// Area (mm2) and bounding box (min x, min y, max x, max y) of primitives, by sampling a 5 um grid.
    fn coverage(prims: &[GPrim]) -> (f64, [f64; 4]) {
        let reach = prims
            .iter()
            .map(|p| match *p {
                GPrim::Circle { d, x, y } => x.hypot(y) + d / 2.0,
                GPrim::Rect { w, h, x, y, .. } => x.hypot(y) + w.hypot(h) / 2.0,
            })
            .fold(0.0, f64::max)
            + 0.02;
        let step = 0.005;
        let n = (reach / step).ceil() as i64;
        let (mut count, mut bb) = (0u64, [f64::MAX, f64::MAX, f64::MIN, f64::MIN]);
        for i in -n..=n {
            for j in -n..=n {
                let p = [i as f64 * step, j as f64 * step];
                if prims.iter().any(|q| prim_contains(p, *q)) {
                    count += 1;
                    bb = [bb[0].min(p[0]), bb[1].min(p[1]), bb[2].max(p[0]), bb[3].max(p[1])];
                }
            }
        }
        (count as f64 * step * step, bb)
    }

    /// A board with one footprint (at (10, 10), turned `fp_rot` degrees) holding one top-side pad
    /// of `shape`, `w` x `h` mm, at the footprint origin.
    fn one_pad_pcb(shape: PadShape, w: f64, h: f64, fp_rot: f32) -> Pcb {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            ..Pcb::default()
        };
        let pad = PadDef {
            number: "1".into(),
            pos: [Nm::ZERO, Nm::ZERO],
            size: [Nm::from_mm(w), Nm::from_mm(h)],
            shape,
            layers: PadLayers::Top,
            ..Default::default()
        };
        pcb.fp_defs.insert(
            "P".into(),
            FootprintDef {
                layers: Default::default(),
                name: "P".into(),
                prefix: "X".into(),
                pads: vec![pad],
                ..Default::default()
            },
        );
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "P".into(),
            designator: "U9".into(),
            comment: String::new(),
            pos: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            rot_deg: fp_rot,
            bottom: false,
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
        pcb
    }

    #[test]
    fn turned_rectangle_macro_has_the_pad_area_and_extent_at_several_angles() {
        let (w, h) = (1.2, 0.6);
        for angle in [30.0_f32, 45.0, -60.0, 120.0] {
            let g = top_file(&one_pad_pcb(PadShape::Rect, w, h, angle));
            assert!(g.regions.is_empty(), "angle {angle}: no region");
            assert_eq!(g.flashes.len(), 1, "angle {angle}: one flash");
            let (area, bb) = coverage(&flash_prims(&g, &g.flashes[0]));
            assert!((area - w * h).abs() < 0.01 * w * h, "angle {angle}: area {area}");
            let a = (angle as f64).to_radians();
            let hw = (w / 2.0) * a.cos().abs() + (h / 2.0) * a.sin().abs();
            let hh = (w / 2.0) * a.sin().abs() + (h / 2.0) * a.cos().abs();
            for (got, want) in [(bb[2], hw), (-bb[0], hw), (bb[3], hh), (-bb[1], hh)] {
                assert!((got - want).abs() < 0.01, "angle {angle}: extent {got} want {want}");
            }
        }
    }

    #[test]
    fn turned_rectangle_macro_turns_the_way_the_board_pad_does() {
        // A 2.0 x 0.6 mm pad turned 30 degrees on the board. A point of the pad in board turns lands
        // at (x, -y) in the output frame (y up); the mirror point of the other turn does not.
        let g = top_file(&one_pad_pcb(PadShape::Rect, 2.0, 0.6, 30.0));
        let prims = flash_prims(&g, &g.flashes[0]);
        let dark = |p: [f64; 2]| prims.iter().any(|q| prim_contains(p, *q));
        let on_board = rot([0.9, 0.25], 30.0);
        assert!(dark([on_board[0], -on_board[1]]), "the turned pad covers its own corner");
        let other = rot([0.9, 0.25], -30.0);
        assert!(!dark([other[0], -other[1]]), "the opposite turn is not the pad");
        // The macro is defined before the aperture that uses it.
        let text = text_of(file(
            &write_test(&one_pad_pcb(PadShape::Rect, 2.0, 0.6, 30.0), vec![Layer::Top]),
            "Demo-TopLayer.gbr",
        ));
        assert!(text.find("%AMPCBM0*").unwrap() < text.find("%ADD").unwrap());
    }

    #[test]
    fn rounded_and_oval_pads_are_macros_at_any_angle() {
        // 1.2 x 0.6 mm: a round rectangle with corner radius 0.3 mm loses (4 - pi) r^2 at each corner set;
        // an oval is a 0.6 mm wide, 0.6 mm high stadium of length 1.2 mm.
        let (w, h, r) = (1.2_f64, 0.6_f64, 0.3_f64);
        let round_rect = w * h - (4.0 - std::f64::consts::PI) * r * r;
        let oval = (w - h) * h + std::f64::consts::PI * (h / 2.0) * (h / 2.0);
        for angle in [0.0_f32, 30.0, 45.0] {
            let mut pcb = one_pad_pcb(PadShape::Rect, w, h, angle);
            pcb.fp_defs.get_mut("P").expect("the test footprint").pads[0].corner_radius = Nm::from_mm(0.3);
            let g = top_file(&pcb);
            assert!(g.regions.is_empty(), "round rectangle at {angle}: no region");
            let (area, _) = coverage(&flash_prims(&g, &g.flashes[0]));
            assert!((area - round_rect).abs() < 0.01 * round_rect, "round rectangle at {angle}: area {area}");
        }
        for angle in [30.0_f32, 45.0] {
            let g = top_file(&one_pad_pcb(PadShape::Slot, w, h, angle));
            assert!(g.regions.is_empty(), "oval at {angle}: no region");
            let (area, _) = coverage(&flash_prims(&g, &g.flashes[0]));
            assert!((area - oval).abs() < 0.01 * oval, "oval at {angle}: area {area} want {oval}");
        }
    }

    #[test]
    fn every_file_has_its_x2_function_polarity_and_project_attributes() {
        let pcb = plane_board(Some(NetId(2)));
        let files = write_test(
            &pcb,
            vec![Layer::Top, Layer::Mid(1), Layer::Bottom, Layer::TopSolder, Layer::TopPaste, Layer::TopOverlay],
        );
        let want = [
            ("Demo-TopLayer.gbr", "Copper,L1,Top", "Positive"),
            ("Demo-Mid-Layer1.gbr", "Copper,L2,Inr,Plane", "Positive"),
            ("Demo-BottomLayer.gbr", "Copper,L4,Bot", "Positive"),
            ("Demo-TopSolder.gbr", "Soldermask,Top", "Negative"),
            ("Demo-TopPaste.gbr", "Paste,Top", "Positive"),
            ("Demo-TopOverlay.gbr", "Legend,Top", "Positive"),
            ("Demo-Profile.gbr", "Profile,NP", "Positive"),
        ];
        for (name, function, polarity) in want {
            let f = file(&files, name);
            let g = Gbr::parse(&text_of(f));
            assert!(g.has_header(&format!("TF.FileFunction,{function}")), "{name}: {:?}", g.header);
            assert!(g.has_header(&format!("TF.FilePolarity,{polarity}")), "{name}: {:?}", g.header);
            assert!(g.has_header("TF.Part,Single"), "{name}");
            assert!(g.header.iter().any(|h| h.starts_with("TF.SameCoordinates,")), "{name}");
            assert!(g.header.iter().any(|h| h.starts_with("TF.ProjectId,Demo,")), "{name}");
            let attrs = attributes_of(f);
            assert_eq!(attrs["attributes"]["FileFunction"], function, "{name}");
            assert_eq!(attrs["attributes"]["FilePolarity"], polarity, "{name}");
        }
        // The pads and the via keep their aperture functions on the copper file.
        let top = attributes_of(file(&files, "Demo-TopLayer.gbr"));
        assert!(top["apertures"].as_array().unwrap().iter().any(|a| a["AperFunction"] == "ComponentPad"));
    }

    #[test]
    fn job_file_is_json_and_matches_the_files_and_stackup() {
        let pcb = plane_board(Some(NetId(2)));
        let files = write_test(&pcb, vec![Layer::Top, Layer::Mid(1), Layer::Bottom, Layer::TopSolder]);
        let job = job_file(&pcb, "Demo", &files);
        assert_eq!(job.name, "Demo.gbrjob");
        let v: serde_json::Value = serde_json::from_slice(&job.bytes).expect("the job file is JSON");
        assert_eq!(v["GeneralSpecs"]["ProjectId"]["Name"], "Demo");
        assert_eq!(v["GeneralSpecs"]["LayerNumber"], 4);
        assert_eq!(v["GeneralSpecs"]["Size"]["X"], 40.0);
        assert_eq!(v["GeneralSpecs"]["Size"]["Y"], 30.0);
        let thickness = v["GeneralSpecs"]["BoardThickness"].as_f64().unwrap();
        assert!((thickness - 1.6).abs() < 1e-6, "board thickness {thickness}");
        // The stack-up rows, top to bottom, add up to the board thickness.
        let stack = v["MaterialStackup"].as_array().unwrap();
        assert_eq!(stack.len(), pcb.stackup.layers.len());
        let sum: f64 = stack.iter().map(|r| r["Thickness"].as_f64().unwrap()).sum();
        assert!((sum - thickness).abs() < 1e-6, "stack sums to {sum}");
        let dielectrics: Vec<&serde_json::Value> = stack.iter().filter(|r| r["Type"] == "Dielectric").collect();
        assert_eq!(dielectrics.len(), 3);
        assert!(dielectrics.iter().all(|d| (d["DielectricConstant"].as_f64().unwrap() - 4.8).abs() < 1e-3));
        // Every Gerber file is listed, with the function and polarity its own header carries.
        let listed = v["FilesAttributes"].as_array().unwrap();
        assert_eq!(listed.len(), files.len());
        for row in listed {
            let f = file(&files, row["Path"].as_str().unwrap());
            assert_eq!(row["FileFunction"].as_str(), header_value(&f.bytes, "TF.FileFunction").as_deref());
            assert_eq!(row["FilePolarity"].as_str(), header_value(&f.bytes, "TF.FilePolarity").as_deref());
        }
        assert!(listed
            .iter()
            .any(|r| r["Path"] == "Demo-Mid-Layer1.gbr" && r["FileFunction"] == "Copper,L2,Inr,Plane"));
        assert!(listed.iter().any(|r| r["Path"] == "Demo-TopSolder.gbr" && r["FilePolarity"] == "Negative"));
        // Two design-rule groups: outer and inner copper.
        assert_eq!(v["DesignRules"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn signal_layers_keep_the_plain_copper_function() {
        let pcb = plane_board(Some(NetId(2)));
        let files = write_test(&pcb, vec![Layer::Top]);
        let g = Gbr::parse(&text_of(file(&files, "Demo-TopLayer.gbr")));
        assert!(g.has_header("TF.FileFunction,Copper,L1,Top"));
    }

    #[test]
    fn a_board_note_is_never_plotted() {
        use crate::model::BoardNote;
        let mut pcb = demo_pcb();
        let before = write_test(&pcb, vec![]);
        let mm = Nm::from_mm;
        pcb.notes.push(BoardNote {
            locked: false,
            min: [mm(10.0), mm(10.0)],
            max: [mm(30.0), mm(20.0)],
            text: "Note text that must not appear".into(),
            style: None,
        });
        let after = write_test(&pcb, vec![]);
        assert_eq!(before.len(), after.len());
        for (a, b) in before.iter().zip(&after) {
            assert_eq!(a.name, b.name);
            assert!(a.bytes == b.bytes, "{} changed by a note", a.name);
        }
        assert!(after.iter().all(|f| !text_of(f).contains("must not appear")));
    }

    #[test]
    fn each_graphic_shape_is_written_on_its_own_layer() {
        use crate::model::{BoardGraphic, BoardShapeKind};
        let mut pcb = demo_pcb();
        pcb.graphics.clear();
        let mm = Nm::from_mm;
        let p = |x: f64, y: f64| [mm(x), mm(y)];
        let m3 = Layer::Mechanical(3);
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: m3,
            width: mm(0.2),
            shape: BoardShapeKind::Circle {
                c: p(20.0, 20.0),
                r: mm(2.0),
                filled: false,
            },
        });
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: m3,
            width: mm(0.1),
            shape: BoardShapeKind::Rect {
                min: p(30.0, 10.0),
                max: p(36.0, 14.0),
                filled: true,
                r: crate::units::Nm::ZERO,
            },
        });
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::TopOverlay,
            width: mm(0.2),
            shape: BoardShapeKind::Bezier {
                points: vec![p(5.0, 30.0), p(8.0, 25.0), p(12.0, 35.0), p(15.0, 30.0)],
            },
        });
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::TopOverlay,
            width: mm(0.2),
            shape: BoardShapeKind::Polygon {
                points: vec![p(40.0, 30.0), p(46.0, 30.0), p(43.0, 36.0)],
                filled: true,
            },
        });
        let files = write_test(&pcb, vec![m3, Layer::TopOverlay]);
        let m3_file = Gbr::parse(&text_of(file(&files, &file_name("Demo", Some(m3)))));
        // The circle is a closed chain of short strokes; the filled rectangle is one region.
        assert!(m3_file.draws.len() >= 72, "circle strokes: {}", m3_file.draws.len());
        assert_eq!(m3_file.regions.iter().filter(|r| !r.clear).count(), 1, "the filled rectangle");
        let overlay = Gbr::parse(&text_of(file(&files, &file_name("Demo", Some(Layer::TopOverlay)))));
        assert!(overlay.draws.len() >= 16, "the bezier strokes: {}", overlay.draws.len());
        assert_eq!(overlay.regions.iter().filter(|r| !r.clear).count(), 1, "the filled triangle");
    }

    #[test]
    fn a_line_moved_to_another_layer_is_written_there() {
        use crate::model::BoardLine;
        let mut pcb = demo_pcb();
        pcb.lines.clear();
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::Mechanical(1),
            a: [Nm::from_mm(1.0), Nm::from_mm(1.0)],
            b: [Nm::from_mm(9.0), Nm::from_mm(1.0)],
            width: Nm::from_mm(0.2),
        });
        let on_mech = write_test(&pcb, vec![Layer::Mechanical(1), Layer::Top]);
        assert!(Gbr::parse(&text_of(file(&on_mech, &file_name("Demo", Some(Layer::Mechanical(1))))))
            .draws
            .iter()
            .any(|d| d.from.0 == 1_000_000));
        // What the Properties layer combo does: the line's layer is set to a copper layer, as any board layer may be.
        pcb.lines[0].layer = Layer::Top;
        let moved = write_test(&pcb, vec![Layer::Mechanical(1), Layer::Top]);
        assert!(Gbr::parse(&text_of(file(&moved, &file_name("Demo", Some(Layer::Top)))))
            .draws
            .iter()
            .any(|d| d.from.0 == 1_000_000 && d.to.0 == 9_000_000));
        assert!(!Gbr::parse(&text_of(file(&moved, &file_name("Demo", Some(Layer::Mechanical(1))))))
            .draws
            .iter()
            .any(|d| d.from.0 == 1_000_000));
    }
}

#[cfg(test)]
mod via_span_tests {
    use super::*;
    use crate::model::{demo_pcb, Stackup, Via};

    const STAMP: &str = "2026-01-01T00:00:00+00:00";

    fn files_of(pcb: &Pcb, layers: Vec<Layer>) -> Vec<OutFile> {
        write_at(
            pcb,
            &GerberOptions {
                prefix: "D".into(),
                layers,
                ..Default::default()
            },
            STAMP,
        )
        .unwrap()
    }

    fn text(files: &[OutFile], layer: Layer) -> String {
        let name = file_name("D", Some(layer));
        let f = files.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name}"));
        String::from_utf8(f.bytes.clone()).unwrap()
    }

    #[test]
    fn tented_via_has_no_mask_opening_on_that_side() {
        let mut pcb = demo_pcb();
        pcb.vias[0].tented = [true, false];
        let files = files_of(&pcb, vec![Layer::TopSolder, Layer::BottomSolder]);
        assert!(!text(&files, Layer::TopSolder).contains("ViaPad"));
        assert!(text(&files, Layer::BottomSolder).contains("ViaPad"));
    }

    #[test]
    fn untented_through_via_is_open_on_both_sides() {
        let files = files_of(&demo_pcb(), vec![Layer::TopSolder, Layer::BottomSolder]);
        assert!(text(&files, Layer::TopSolder).contains("ViaPad"));
        assert!(text(&files, Layer::BottomSolder).contains("ViaPad"));
    }

    #[test]
    fn via_pads_only_on_the_copper_its_span_covers() {
        // Top-Mid1 microvia on a 4-layer board: pads on Top and Mid1 only, mask on the top side only.
        let pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            stackup: Stackup::with_copper_layers(4),
            vias: vec![Via {
                pos: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
                dia: Nm::from_mm(0.5),
                hole: Nm::from_mm(0.2),
                from: Layer::Top,
                to: Layer::Mid(1),
                ..Default::default()
            }],
            ..Pcb::default()
        };
        let files = files_of(
            &pcb,
            vec![Layer::Top, Layer::Mid(1), Layer::Mid(2), Layer::Bottom, Layer::TopSolder, Layer::BottomSolder],
        );
        assert!(text(&files, Layer::Top).contains("ViaPad"));
        assert!(text(&files, Layer::Mid(1)).contains("ViaPad"));
        assert!(!text(&files, Layer::Mid(2)).contains("ViaPad"));
        assert!(!text(&files, Layer::Bottom).contains("ViaPad"));
        assert!(text(&files, Layer::TopSolder).contains("ViaPad"));
        assert!(!text(&files, Layer::BottomSolder).contains("ViaPad"));
    }
}

#[cfg(test)]
mod style_tests {
    use super::*;
    use crate::model::demo_pcb;

    const STAMP: &str = "2026-01-01T00:00:00+00:00";

    fn write_style(style: GerberStyle) -> Vec<OutFile> {
        write_at(
            &demo_pcb(),
            &GerberOptions {
                prefix: "Demo".into(),
                layers: vec![],
                style,
            },
            STAMP,
        )
        .unwrap()
    }

    fn text_ending(files: &[OutFile], suffix: &str) -> String {
        let f = files
            .iter()
            .find(|f| f.name.ends_with(suffix))
            .unwrap_or_else(|| panic!("no file ending {suffix}"));
        String::from_utf8(f.bytes.clone()).unwrap()
    }

    #[test]
    fn inches_set_the_unit_and_the_length_text() {
        let mm = text_ending(&write_style(GerberStyle::default()), "TopLayer.gbr");
        assert!(mm.contains("%MOMM*%") && !mm.contains("%MOIN*%"), "the default is millimetres");
        let inch = text_ending(
            &write_style(GerberStyle {
                inch: true,
                ..Default::default()
            }),
            "TopLayer.gbr",
        );
        assert!(inch.contains("%MOIN*%") && !inch.contains("%MOMM*%"), "{inch}");
        // Apertures in inches: 1.27 mm = 0.05 inch, 0.254 mm = 0.01 inch.
        assert_eq!(len_str(1_270_000, true), "0.05");
        assert_eq!(len_str(254_000, true), "0.01");
        assert_eq!(len_str(300_000, false), "0.3", "millimetres as before");
    }

    #[test]
    fn coordinate_steps_follow_the_format() {
        let mm46 = GerberStyle::default();
        assert_eq!(mm46.coord(1_000_000.0), 1_000_000, "1 mm in 4.6 is a million steps");
        let mm25 = GerberStyle {
            int_digits: 2,
            frac_digits: 5,
            ..Default::default()
        };
        assert_eq!(mm25.coord(1_000_000.0), 100_000, "2.5: 10 nm steps");
        let inch46 = GerberStyle {
            inch: true,
            ..Default::default()
        };
        assert_eq!(inch46.coord(25_400_000.0), 1_000_000, "1 inch in 4.6");
        assert!(mm25.format_lines().contains("%FSLAX25Y25*%"));
        assert!(GerberStyle { trailing_zeros: true, ..mm46 }.format_lines().contains("%FSTAX46Y46*%"));
    }

    #[test]
    fn trailing_zeros_are_omitted_and_padded_back_by_the_reader() {
        let t = GerberStyle {
            trailing_zeros: true,
            ..Default::default()
        };
        // 1000 in the 4.6 format is 0000001000: the trailing zeros go, the leading ones stay.
        assert_eq!(t.coord_text(1000), "0000001");
        assert_eq!(t.coord_text(0), "0");
        assert_eq!(t.coord_text(-1000), "-0000001");
        let l = GerberStyle::default();
        assert_eq!(l.coord_text(1000), "1000", "leading zeros omitted: the plain number");
    }

    #[test]
    fn a_board_too_large_for_the_format_is_an_error() {
        let style = GerberStyle {
            int_digits: 1,
            ..Default::default()
        };
        let r = write_at(
            &demo_pcb(),
            &GerberOptions {
                prefix: "Demo".into(),
                layers: vec![],
                style,
            },
            STAMP,
        );
        assert!(r.is_err(), "the demo board is larger than 9.999999 mm");
    }

    #[test]
    fn x2_off_writes_no_attributes() {
        let files = write_style(GerberStyle {
            x2: false,
            ..Default::default()
        });
        let top = text_ending(&files, "TopLayer.gbr");
        assert!(!top.contains("%TF.") && !top.contains("%TA.") && !top.contains("%TO."), "{top}");
        assert!(top.contains("%FSLAX46Y46*%") && top.contains("%MOMM*%"));
        let on = text_ending(&write_style(GerberStyle::default()), "TopLayer.gbr");
        assert!(on.contains("%TF.FileFunction,Copper,L1,Top*%"));
    }

    #[test]
    fn the_outline_can_sit_on_a_chosen_layer() {
        let default = write_style(GerberStyle::default());
        assert!(
            default.iter().any(|f| f.name.ends_with("-Profile.gbr")),
            "the profile has its own file as before"
        );
        let style = GerberStyle {
            outline_layer: Some(Layer::Top),
            ..Default::default()
        };
        let files = write_style(style);
        assert!(!files.iter().any(|f| f.name.ends_with("-Profile.gbr")), "no separate profile file");
        let top = text_ending(&files, "TopLayer.gbr");
        assert!(top.contains("%TA.AperFunction,Profile*%"), "the outline is drawn on the top layer");
    }

    #[test]
    fn a_layer_list_picks_the_files() {
        let files = write_at(
            &demo_pcb(),
            &GerberOptions {
                prefix: "Demo".into(),
                layers: vec![Layer::Top],
                style: GerberStyle::default(),
            },
            STAMP,
        )
        .unwrap();
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Demo-TopLayer.gbr", "Demo-Profile.gbr"], "the chosen layer and the profile");
    }
}
