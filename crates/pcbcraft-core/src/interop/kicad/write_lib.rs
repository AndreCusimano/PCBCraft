//! `SymbolDef`/`FootprintDef` → KiCad `.kicad_sym` / `.kicad_mod` text, and library export.
//! Written from the public KiCad file-format documentation; no KiCad code.
//!
//! Symbols: PCBCraft sheet units (10 mil, Y down) become millimetres with Y up. Footprints: millimetres
//! with Y down, as in PCBCraft. Pad stacks (per-layer shapes) have no documented KiCad 9 syntax in the
//! pages used here, so only the top shape is written and a warning is reported.

use std::path::{Path, PathBuf};

use crate::interop::kicad::MM_PER_SCH_UNIT;
use crate::interop::sexpr::{self, Sx};
use crate::interop::Imported;
use crate::model::{FootprintDef, FpGraphic, Layer, ModelRef, PadDef, PadLayers, PadShape, PinDef, PinType, SymGraphic, SymStroke, SymbolDef, TextAlign};
use crate::units::{Nm, Pt};
use crate::util::overbar::overbar_to_kicad;

const KICAD_SYM_VERSION: &str = "20241209";
const KICAD_FP_VERSION: &str = "20241229";
/// Pin and property text size in mm (KiCad default 50 mil).
const SYM_FONT_MM: f64 = 1.27;
/// Symbol body line width in mm (the 1.0 stroke of PCBCraft).
const SYM_LINE_MM: f64 = 0.254;
/// Footprint silkscreen/courtyard-independent reference text thickness in mm.
const FP_TEXT_THICKNESS_MM: f64 = 0.15;
/// Courtyard line width in mm.
const COURTYARD_MM: f64 = 0.05;
/// Distance of the reference and value texts from the courtyard, in mm.
const FP_TEXT_GAP_MM: f64 = 0.8;

// ---------------------------------------------------------------- s-expression helpers

fn tok(s: &str) -> Sx {
    Sx::atom(s)
}
fn txt(s: &str) -> Sx {
    Sx::str(s)
}
fn num(v: f64) -> Sx {
    Sx::num_atom(v)
}
fn l(head: &str, args: Vec<Sx>) -> Sx {
    Sx::list(head, args)
}
fn xy(x: f64, y: f64) -> Sx {
    l("xy", vec![num(x), num(y)])
}
/// `(start x y)`, `(end x y)`, `(center x y)`, ...
fn pair(head: &str, x: f64, y: f64) -> Sx {
    l(head, vec![num(x), num(y)])
}
/// `(at x y)`, with the angle only when it is not zero.
fn at_pt(x: f64, y: f64, angle: f64) -> Sx {
    let mut a = vec![num(x), num(y)];
    if angle != 0.0 {
        a.push(num(angle));
    }
    l("at", a)
}
fn mm(v: Nm) -> f64 {
    v.mm64()
}

// ---------------------------------------------------------------- symbols

/// PCBCraft sheet units (10 mil, Y down) → KiCad symbol millimetres (Y up).
fn sym_xy(p: [f32; 2]) -> (f64, f64) {
    (p[0] as f64 * MM_PER_SCH_UNIT, -(p[1] as f64) * MM_PER_SCH_UNIT)
}

fn sym_pts(pts: &[[f32; 2]]) -> Sx {
    l(
        "pts",
        pts.iter()
            .map(|p| {
                let (x, y) = sym_xy(*p);
                xy(x, y)
            })
            .collect(),
    )
}

fn stroke_mm(s: SymStroke) -> f64 {
    match s {
        SymStroke::Line => SYM_LINE_MM,
        SymStroke::Thick14 => SYM_LINE_MM * 1.4,
        SymStroke::Thick16 => SYM_LINE_MM * 1.6,
    }
}

fn stroke_sx(width: f64) -> Sx {
    l("stroke", vec![l("width", vec![num(width)]), l("type", vec![tok("default")])])
}

fn fill_sx(filled: bool) -> Sx {
    // KiCad: "outline" fills with the stroke colour, "none" leaves the inside empty.
    l("fill", vec![l("type", vec![tok(if filled { "outline" } else { "none" })])])
}

fn effects(size_mm: f64, hidden: bool, justify: Option<&str>) -> Sx {
    let mut a = vec![l("font", vec![l("size", vec![num(size_mm), num(size_mm)])])];
    if let Some(j) = justify {
        a.push(l("justify", vec![tok(j)]));
    }
    if hidden {
        a.push(tok("hide"));
    }
    l("effects", a)
}

/// PCBCraft electrical pin type → KiCad keyword.
fn pin_type_name(t: PinType) -> &'static str {
    match t {
        PinType::Input => "input",
        PinType::Output => "output",
        PinType::Bidirectional => "bidirectional",
        PinType::Passive => "passive",
        PinType::Power => "power_in",
        PinType::OpenCollector => "open_collector",
        PinType::OpenEmitter => "open_emitter",
        PinType::HiZ => "tri_state",
    }
}

fn pin_sx(p: &PinDef) -> Sx {
    // PCBCraft `dir` is the direction from the tip towards the body (Y down): 0 +x, 1 +y, 2 -x, 3 -y.
    // KiCad's pin angle is the same direction in a Y-up frame, counter-clockwise from +x.
    let angle = match p.dir % 4 {
        0 => 0.0,
        1 => 270.0,
        2 => 180.0,
        _ => 90.0,
    };
    let (x, y) = sym_xy(p.pos);
    let kicad = overbar_to_kicad(&p.name);
    let name = if p.name.is_empty() { "~" } else { kicad.as_str() };
    l(
        "pin",
        vec![
            tok(pin_type_name(p.ptype)),
            tok("line"),
            l("at", vec![num(x), num(y), num(angle)]),
            l("length", vec![num(p.len as f64 * MM_PER_SCH_UNIT)]),
            l("name", vec![txt(name), effects(SYM_FONT_MM, !p.show_name, None)]),
            l("number", vec![txt(&p.number), effects(SYM_FONT_MM, !p.show_number, None)]),
        ],
    )
}

fn graphic_sx(g: &SymGraphic) -> Sx {
    // The curves and a rectangle with round corners go out as polylines through their sampled outline.
    if let Some((mut pts, closed)) = g.curve_outline() {
        let filled = match g {
            SymGraphic::Rect { filled, .. } | SymGraphic::Ellipse { filled, .. } => *filled,
            _ => false,
        };
        if closed {
            if let Some(&first) = pts.first() {
                pts.push(first);
            }
        }
        return l("polyline", vec![sym_pts(&pts), stroke_sx(SYM_LINE_MM), fill_sx(filled)]);
    }
    match g {
        SymGraphic::Line { a, b, stroke, .. } => l("polyline", vec![sym_pts(&[*a, *b]), stroke_sx(stroke_mm(*stroke)), fill_sx(false)]),
        SymGraphic::Polyline { pts, stroke, .. } => l("polyline", vec![sym_pts(pts), stroke_sx(stroke_mm(*stroke)), fill_sx(false)]),
        // Drawn through `curve_outline` above.
        SymGraphic::Ellipse { .. } | SymGraphic::EllArc { .. } | SymGraphic::Bezier { .. } => unreachable!("written through curve_outline"),
        SymGraphic::Polygon { pts, filled, .. } => {
            // KiCad closes a polyline by repeating its first point.
            let mut closed = pts.clone();
            if let Some(&first) = pts.first() {
                closed.push(first);
            }
            l("polyline", vec![sym_pts(&closed), stroke_sx(SYM_LINE_MM), fill_sx(*filled)])
        }
        SymGraphic::Rect { min, max, filled, .. } => {
            let (x0, y0) = sym_xy(*min);
            let (x1, y1) = sym_xy(*max);
            l(
                "rectangle",
                vec![pair("start", x0, y0), pair("end", x1, y1), stroke_sx(SYM_LINE_MM), fill_sx(*filled)],
            )
        }
        SymGraphic::Circle { c, r, filled, .. } => {
            let (x, y) = sym_xy(*c);
            l(
                "circle",
                vec![
                    pair("center", x, y),
                    l("radius", vec![num(*r as f64 * MM_PER_SCH_UNIT)]),
                    stroke_sx(SYM_LINE_MM),
                    fill_sx(*filled),
                ],
            )
        }
        SymGraphic::Arc { c, r, start_deg, end_deg, .. } => {
            // The arc is c + r*(cos a, sin a) in PCBCraft's frame (Y down), like the editor draws it.
            let pt = |deg: f64| {
                let t = deg.to_radians();
                let x = c[0] as f64 + *r as f64 * t.cos();
                let y = c[1] as f64 + *r as f64 * t.sin();
                (x * MM_PER_SCH_UNIT, -y * MM_PER_SCH_UNIT)
            };
            let (sx, sy) = pt(*start_deg as f64);
            let (mx, my) = pt((*start_deg as f64 + *end_deg as f64) / 2.0);
            let (ex, ey) = pt(*end_deg as f64);
            l(
                "arc",
                vec![
                    pair("start", sx, sy),
                    pair("mid", mx, my),
                    pair("end", ex, ey),
                    stroke_sx(SYM_LINE_MM),
                    fill_sx(false),
                ],
            )
        }
        SymGraphic::Text { pos, text, size, align, .. } => {
            let (x, y) = sym_xy(*pos);
            let justify = match align {
                TextAlign::CenterBottom => Some("bottom"),
                TextAlign::CenterCenter => None,
                TextAlign::LeftCenter => Some("left"),
            };
            // KiCad's own variable for the part value.
            let text = overbar_to_kicad(&text.replace("{value}", "${VALUE}"));
            l(
                "text",
                vec![txt(&text), at3(x, y, 0.0), effects(*size as f64 * MM_PER_SCH_UNIT, false, justify)],
            )
        }
    }
}

/// `(at x y angle)` with the angle always written (symbol texts and properties need all three).
fn at3(x: f64, y: f64, angle: f64) -> Sx {
    l("at", vec![num(x), num(y), num(angle)])
}

fn symbol_property(key: &str, value: &str, hidden: bool) -> Sx {
    l("property", vec![txt(key), txt(value), at3(0.0, 0.0, 0.0), effects(SYM_FONT_MM, hidden, None)])
}

/// One unit sub-symbol `Name_<unit>_1`, or None when it has nothing to draw.
fn unit_sx(name: &str, unit: usize, items: Vec<Sx>) -> Option<Sx> {
    if items.is_empty() {
        return None;
    }
    let mut a = vec![txt(&format!("{name}_{unit}_1"))];
    a.extend(items);
    Some(l("symbol", a))
}

fn symbol_sx(d: &SymbolDef, warnings: &mut Vec<String>) -> Sx {
    let mut items: Vec<Sx> = vec![txt(&d.name)];
    if d.pins.iter().all(|p| !p.show_number) {
        items.push(l("pin_numbers", vec![tok("hide")]));
    }
    let mut pin_names = vec![l("offset", vec![num(0.0)])];
    if d.pins.iter().all(|p| !p.show_name) {
        pin_names.push(tok("hide"));
    }
    items.push(l("pin_names", pin_names));
    items.push(l("exclude_from_sim", vec![tok("no")]));
    items.push(l("in_bom", vec![tok("yes")]));
    items.push(l("on_board", vec![tok("yes")]));
    if d.power.is_some() {
        items.push(l("power", vec![]));
    }
    let reference = if !d.prefix.is_empty() {
        d.prefix.as_str()
    } else if d.power.is_some() {
        "#PWR"
    } else {
        "X"
    };
    items.push(symbol_property("Reference", reference, false));
    items.push(symbol_property("Value", &d.default_value, false));
    items.push(symbol_property("Footprint", "", true));
    items.push(symbol_property("Datasheet", "", true));
    items.push(symbol_property("Description", &d.description, true));

    // Unit 0 holds the drawing shared by all units (and the pins shared by all units of a multi-part
    // symbol, `part == 0`); unit k holds the pins of part k. A single-part symbol has only unit 1.
    let parts = d.parts.max(1) as usize;
    let unit_of = |p: &PinDef, warnings: &mut Vec<String>| -> usize {
        if parts == 1 {
            1
        } else if p.part == 0 {
            0
        } else if (p.part as usize) <= parts {
            p.part as usize
        } else {
            warnings.push(format!("{}: pin {} is in part {} of {}; written in part 1", d.name, p.number, p.part, parts));
            1
        }
    };
    let mut zero: Vec<Sx> = d.graphics.iter().map(graphic_sx).collect();
    let mut per_unit: Vec<Vec<Sx>> = vec![vec![]; parts + 1];
    for p in &d.pins {
        let u = unit_of(p, warnings);
        if u == 0 {
            zero.push(pin_sx(p));
        } else {
            per_unit[u].push(pin_sx(p));
        }
    }
    let mut units = vec![unit_sx(&d.name, 0, zero)];
    for (k, pins) in per_unit.into_iter().enumerate().skip(1) {
        units.push(unit_sx(&d.name, k, pins));
    }
    items.extend(units.into_iter().flatten());
    l("symbol", items)
}

/// The `.kicad_sym` text of a library holding `symbols`, with the warnings found on the way.
pub fn write_sym_lib_checked(symbols: &[SymbolDef]) -> Imported<String> {
    let mut warnings = vec![];
    let mut items = vec![l("version", vec![tok(KICAD_SYM_VERSION)]), l("generator", vec![txt("pcbcraft")])];
    for d in symbols {
        items.push(symbol_sx(d, &mut warnings));
    }
    Imported {
        value: sexpr::write(&l("kicad_symbol_lib", items)),
        warnings,
    }
}

/// The `.kicad_sym` text of a library holding `symbols`.
pub fn write_sym_lib(symbols: &[SymbolDef]) -> String {
    write_sym_lib_checked(symbols).value
}

// ---------------------------------------------------------------- footprints

/// PCBCraft layer → KiCad canonical layer name; None when KiCad has no equivalent.
fn fp_layer_name(layer: Layer) -> Option<String> {
    Some(match layer {
        Layer::Top => "F.Cu".into(),
        Layer::Bottom => "B.Cu".into(),
        Layer::Mid(n) => format!("In{n}.Cu"),
        Layer::TopOverlay => "F.SilkS".into(),
        Layer::BottomOverlay => "B.SilkS".into(),
        Layer::TopPaste => "F.Paste".into(),
        Layer::BottomPaste => "B.Paste".into(),
        Layer::TopSolder => "F.Mask".into(),
        Layer::BottomSolder => "B.Mask".into(),
        Layer::AssemblyTop => "F.Fab".into(),
        Layer::AssemblyBottom => "B.Fab".into(),
        Layer::Mechanical(n) if (1..=9).contains(&n) => format!("User.{n}"),
        _ => return None,
    })
}

fn fp_stroke(width: f64) -> Sx {
    l("stroke", vec![l("width", vec![num(width)]), l("type", vec![tok("solid")])])
}

fn fp_text_property(key: &str, value: &str, y: f64, layer: &str, hidden: bool) -> Sx {
    let mut fx = vec![l(
        "font",
        vec![l("size", vec![num(1.0), num(1.0)]), l("thickness", vec![num(FP_TEXT_THICKNESS_MM)])],
    )];
    if hidden {
        fx.push(tok("hide"));
    }
    l(
        "property",
        vec![txt(key), txt(value), at_pt(0.0, y, 0.0), l("layer", vec![txt(layer)]), l("effects", fx)],
    )
}

/// Pad layers as KiCad names them (`*.Cu` for every copper layer of a drilled pad).
fn pad_layer_names(p: &PadDef) -> Vec<&'static str> {
    let (cu, paste, mask) = match p.layers {
        PadLayers::Top => ("F.Cu", "F.Paste", "F.Mask"),
        PadLayers::Bottom => ("B.Cu", "B.Paste", "B.Mask"),
        PadLayers::Through => ("*.Cu", "F.Paste", "*.Mask"),
    };
    let mut v = vec![cu];
    if p.paste {
        v.push(paste);
    }
    v.push(mask);
    v
}

fn pad_sx(p: &PadDef, warnings: &mut Vec<String>) -> Sx {
    let through = p.layers == PadLayers::Through || p.hole > Nm::ZERO;
    if p.layers == PadLayers::Through && p.hole == Nm::ZERO {
        warnings.push(format!("pad {}: through-plated pad without a drill", p.number));
    }
    let ptype = if through { "thru_hole" } else { "smd" };
    let custom = !p.custom.is_empty();
    let shape = if custom {
        "custom"
    } else {
        match p.shape {
            PadShape::Rect if p.corner_radius.0 > 0 => "roundrect",
            PadShape::Rect => "rect",
            PadShape::Round => "circle",
            PadShape::Slot => "oval",
            PadShape::Custom => "rect",
        }
    };
    let mut items = vec![
        txt(&p.number),
        tok(ptype),
        tok(shape),
        at_pt(mm(p.pos[0]), mm(p.pos[1]), p.rot_deg as f64),
        l("size", vec![num(mm(p.size[0])), num(mm(p.size[1]))]),
    ];
    if p.hole > Nm::ZERO {
        let drill = if p.slot > Nm::ZERO {
            l("drill", vec![tok("oval"), num(mm(p.slot)), num(mm(p.hole))])
        } else {
            l("drill", vec![num(mm(p.hole))])
        };
        items.push(drill);
    }
    items.push(l("layers", pad_layer_names(p).into_iter().map(txt).collect()));
    if let (PadShape::Rect, false) = (p.shape, custom || p.corner_radius.0 <= 0) {
        items.push(l("roundrect_rratio", vec![num(p.corner_ratio())]));
    }
    if p.mask_expansion != Nm::ZERO {
        items.push(l("solder_mask_margin", vec![num(mm(p.mask_expansion))]));
    }
    if let Some(e) = p.paste_expansion {
        items.push(l("solder_paste_margin", vec![num(mm(e))]));
    }
    if custom {
        let pts = l("pts", p.custom.iter().map(|q| xy(mm(q[0]), mm(q[1]))).collect());
        items.push(l("options", vec![l("clearance", vec![tok("outline")]), l("anchor", vec![tok("rect")])]));
        items.push(l(
            "primitives",
            vec![l("gr_poly", vec![pts]), l("width", vec![num(0.0)]), l("fill", vec![tok("yes")])],
        ));
    }
    if p.stack.is_some() {
        warnings.push(format!(
            "pad {}: pad stack (inner/bottom shapes) not written; KiCad pad stack syntax is not in the documents used, top shape only",
            p.number
        ));
    }
    l("pad", items)
}

/// A non-plated hole as a KiCad pad without a number.
fn npth_sx(pos: Pt, d: Nm) -> Sx {
    let dm = mm(d);
    l(
        "pad",
        vec![
            txt(""),
            tok("np_thru_hole"),
            tok("circle"),
            at_pt(mm(pos[0]), mm(pos[1]), 0.0),
            l("size", vec![num(dm), num(dm)]),
            l("drill", vec![num(dm)]),
            l("layers", vec![txt("*.Cu"), txt("*.Mask")]),
        ],
    )
}

fn model_sx(m: &ModelRef) -> Sx {
    let xyz = |x: f64, y: f64, z: f64| l("xyz", vec![num(x), num(y), num(z)]);
    l(
        "model",
        vec![
            txt(&m.path),
            l("at", vec![xyz(mm(m.offset[0]), mm(m.offset[1]), mm(m.offset[2]))]),
            l("scale", vec![xyz(m.scale as f64, m.scale as f64, m.scale as f64)]),
            l("rotate", vec![xyz(m.rot_deg[0] as f64, m.rot_deg[1] as f64, m.rot_deg[2] as f64)]),
        ],
    )
}

/// The `.kicad_mod` text of one footprint, with the warnings found on the way.
pub fn write_fp_checked(def: &FootprintDef) -> Imported<String> {
    let mut warnings = vec![];
    let mut items = vec![
        txt(&def.name),
        l("version", vec![tok(KICAD_FP_VERSION)]),
        l("generator", vec![txt("pcbcraft")]),
        l("layer", vec![txt("F.Cu")]),
    ];
    if !def.description.is_empty() {
        items.push(l("descr", vec![txt(&def.description)]));
    }
    let [cmin, cmax] = def.courtyard;
    let ref_text = if def.prefix.is_empty() {
        "REF**".to_string()
    } else {
        format!("{}**", def.prefix)
    };
    items.push(fp_text_property(
        "Reference",
        &ref_text,
        mm(cmin[1]) - FP_TEXT_GAP_MM,
        "F.SilkS",
        !def.show_designator,
    ));
    items.push(fp_text_property("Value", &def.name, mm(cmax[1]) + FP_TEXT_GAP_MM, "F.Fab", false));

    let through = def.pads.iter().any(|p| p.layers == PadLayers::Through || p.hole > Nm::ZERO) || !def.npth.is_empty();
    items.push(l("attr", vec![tok(if through { "through_hole" } else { "smd" })]));

    for g in &crate::model::primitive_graphics(&def.graphics) {
        // Each graphic: its KiCad head, its geometry, its layer and its width.
        let (layer, width, head, geometry, circle) = match g {
            FpGraphic::Rect { .. } => continue,
            FpGraphic::Line { layer, a, b, width } => (
                *layer,
                *width,
                "fp_line",
                vec![pair("start", mm(a[0]), mm(a[1])), pair("end", mm(b[0]), mm(b[1]))],
                false,
            ),
            FpGraphic::Circle { layer, c, r, width } => {
                let (cx, cy, rr) = (mm(c[0]), mm(c[1]), mm(*r));
                (*layer, *width, "fp_circle", vec![pair("center", cx, cy), pair("end", cx + rr, cy)], true)
            }
            FpGraphic::Arc {
                layer,
                c,
                r,
                start_deg,
                end_deg,
                width,
            } => {
                let (cx, cy, rr) = (mm(c[0]), mm(c[1]), mm(*r));
                let pt = |deg: f64| {
                    let t = deg.to_radians();
                    (cx + rr * t.cos(), cy + rr * t.sin())
                };
                let (sx, sy) = pt(*start_deg as f64);
                let (mx, my) = pt((*start_deg as f64 + *end_deg as f64) / 2.0);
                let (ex, ey) = pt(*end_deg as f64);
                (
                    *layer,
                    *width,
                    "fp_arc",
                    vec![pair("start", sx, sy), pair("mid", mx, my), pair("end", ex, ey)],
                    false,
                )
            }
        };
        let Some(name) = fp_layer_name(layer) else {
            warnings.push(format!("{}: graphic on {} not written (no KiCad layer)", def.name, layer.name()));
            continue;
        };
        let mut v = geometry;
        v.push(l("layer", vec![txt(&name)]));
        v.push(fp_stroke(mm(width)));
        if circle {
            v.push(l("fill", vec![tok("no")]));
        }
        items.push(l(head, v));
    }

    if cmin != cmax {
        let (x0, y0, x1, y1) = (mm(cmin[0]), mm(cmin[1]), mm(cmax[0]), mm(cmax[1]));
        items.push(l(
            "fp_rect",
            vec![
                pair("start", x0, y0),
                pair("end", x1, y1),
                l("layer", vec![txt("F.CrtYd")]),
                fp_stroke(COURTYARD_MM),
                l("fill", vec![tok("no")]),
            ],
        ));
    }

    for p in &def.pads {
        items.push(pad_sx(p, &mut warnings));
    }
    for (c, d) in &def.npth {
        items.push(npth_sx(*c, *d));
    }
    if !def.net_ties.is_empty() {
        items.push(l("net_tie_pad_groups", def.net_ties.iter().map(|g| txt(&g.join(","))).collect()));
    }
    for m in &def.models {
        items.push(model_sx(m));
    }
    if !def.bodies.is_empty() {
        warnings.push(format!(
            "{}: {} 3D body(ies) not written; KiCad shows 3D models from model files (use the models list)",
            def.name,
            def.bodies.len()
        ));
    }
    Imported {
        value: sexpr::write(&l("footprint", items)),
        warnings,
    }
}

/// The `.kicad_mod` text of one footprint.
pub fn write_fp(def: &FootprintDef) -> String {
    write_fp_checked(def).value
}

// ---------------------------------------------------------------- library export

/// What `export_library` wrote.
#[derive(Clone, Debug)]
pub struct LibExport {
    pub symbol_lib: PathBuf,
    pub footprint_dir: PathBuf,
    pub footprint_files: Vec<PathBuf>,
    /// The `sym-lib-table` entry for the library (paste into the project's or the global table).
    pub sym_lib_table: PathBuf,
    pub fp_lib_table: PathBuf,
    pub sym_table_snippet: String,
    pub fp_table_snippet: String,
}

/// File-name form of a library or footprint name: letters, digits and `-_.+` kept, the rest `_`.
fn file_stem(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || "-_.+".contains(c) { c } else { '_' })
        .collect();
    if s.is_empty() {
        "unnamed".into()
    } else {
        s
    }
}

/// Writes a KiCad library into `dir`: `<lib>.kicad_sym`, `<lib>.pretty/<footprint>.kicad_mod` for every
/// footprint, and the two table snippets (`sym-lib-table.snippet`, `fp-lib-table.snippet`) whose
/// `uri` entries point at the written files. `dir` should be an absolute path.
pub fn export_library(dir: &Path, lib_name: &str, symbols: &[SymbolDef], footprints: &[FootprintDef]) -> Result<Imported<LibExport>, String> {
    let stem = file_stem(lib_name);
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let mut warnings = vec![];

    let sym_path = dir.join(format!("{stem}.kicad_sym"));
    let sym = write_sym_lib_checked(symbols);
    warnings.extend(sym.warnings);
    std::fs::write(&sym_path, sym.value).map_err(|e| format!("Cannot write {}: {e}", sym_path.display()))?;

    let fp_dir = dir.join(format!("{stem}.pretty"));
    std::fs::create_dir_all(&fp_dir).map_err(|e| format!("Cannot create {}: {e}", fp_dir.display()))?;
    let mut footprint_files = vec![];
    let mut seen = std::collections::BTreeSet::new();
    for d in footprints {
        let fs = write_fp_checked(d);
        warnings.extend(fs.warnings);
        let file = format!("{}.kicad_mod", file_stem(&d.name));
        if !seen.insert(file.clone()) {
            warnings.push(format!("{}: file name {file} already used by another footprint; overwritten", d.name));
        }
        let path = fp_dir.join(&file);
        std::fs::write(&path, fs.value).map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
        footprint_files.push(path);
    }

    let sym_table_snippet = sexpr::write(&l(
        "sym_lib_table",
        vec![
            l("version", vec![tok("7")]),
            l(
                "lib",
                vec![
                    l("name", vec![txt(&stem)]),
                    l("type", vec![txt("KiCad")]),
                    l("uri", vec![txt(&sym_path.display().to_string())]),
                    l("options", vec![txt("")]),
                    l("descr", vec![txt("Exported from PCBCraft")]),
                ],
            ),
        ],
    ));
    let fp_table_snippet = sexpr::write(&l(
        "fp_lib_table",
        vec![
            l("version", vec![tok("7")]),
            l(
                "lib",
                vec![
                    l("name", vec![txt(&stem)]),
                    l("type", vec![txt("KiCad")]),
                    l("uri", vec![txt(&fp_dir.display().to_string())]),
                    l("options", vec![txt("")]),
                    l("descr", vec![txt("Exported from PCBCraft")]),
                ],
            ),
        ],
    ));
    let sym_lib_table = dir.join("sym-lib-table.snippet");
    let fp_lib_table = dir.join("fp-lib-table.snippet");
    std::fs::write(&sym_lib_table, &sym_table_snippet).map_err(|e| format!("Cannot write {}: {e}", sym_lib_table.display()))?;
    std::fs::write(&fp_lib_table, &fp_table_snippet).map_err(|e| format!("Cannot write {}: {e}", fp_lib_table.display()))?;

    Ok(Imported {
        value: LibExport {
            symbol_lib: sym_path,
            footprint_dir: fp_dir,
            footprint_files,
            sym_lib_table,
            fp_lib_table,
            sym_table_snippet,
            fp_table_snippet,
        },
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{builtin_footprints, builtin_symbols, PadStack, PowerStyle};

    fn parse(text: &str) -> Sx {
        sexpr::parse(text).expect("written text must parse")
    }

    fn symbol_named<'a>(root: &'a Sx, name: &str) -> &'a Sx {
        root.children("symbol").find(|s| s.arg(0) == Some(name)).expect("symbol present")
    }

    fn pins_in(sym: &Sx) -> usize {
        sym.children("symbol").map(|u| u.children("pin").count()).sum()
    }

    fn property<'a>(sym: &'a Sx, key: &str) -> Option<&'a str> {
        sym.children("property").find(|p| p.arg(0) == Some(key)).and_then(|p| p.arg(1))
    }

    fn pin_numbered<'a>(sym: &'a Sx, number: &str) -> &'a Sx {
        sym.children("symbol")
            .flat_map(|u| u.children("pin"))
            .find(|p| p.child("number").and_then(|n| n.arg(0)) == Some(number))
            .expect("pin present")
    }

    #[test]
    fn builtin_symbols_parse_back_with_their_pins_and_fields() {
        let defs = builtin_symbols();
        let root = parse(&write_sym_lib(&defs));
        assert_eq!(root.head(), Some("kicad_symbol_lib"));
        assert_eq!(root.value("generator"), Some("pcbcraft"));
        assert_eq!(root.children("symbol").count(), defs.len());
        for d in &defs {
            let sym = symbol_named(&root, &d.name);
            assert_eq!(pins_in(sym), d.pins.len(), "{} pins", d.name);
            assert_eq!(property(sym, "Value"), Some(d.default_value.as_str()), "{}", d.name);
        }
        assert_eq!(property(symbol_named(&root, "Diode"), "Reference"), Some("D"));
        assert_eq!(property(symbol_named(&root, "Ground Port"), "Reference"), Some("#PWR"));
        assert!(symbol_named(&root, "Ground Port").child("power").is_some());
        assert!(symbol_named(&root, "Resistor").child("power").is_none());
    }

    #[test]
    fn pin_positions_flip_y_and_angles_follow_the_direction() {
        let root = parse(&write_sym_lib(&builtin_symbols()));
        let res = symbol_named(&root, "Resistor");
        // Pin 1 tip at (-20, 0) units, direction +x; pin 2 tip at (20, 0), direction -x.
        let at1 = pin_numbered(res, "1").child("at").unwrap();
        assert_eq!((at1.arg_num(0), at1.arg_num(1), at1.arg_num(2)), (Some(-5.08), Some(0.0), Some(0.0)));
        let at2 = pin_numbered(res, "2").child("at").unwrap();
        assert_eq!(at2.arg_num(2), Some(180.0));
        assert_eq!(pin_numbered(res, "1").child("length").unwrap().arg_num(0), Some(2.54));
    }

    #[test]
    fn hidden_numbers_and_names_are_written_as_hide() {
        let root = parse(&write_sym_lib(&builtin_symbols()));
        assert!(symbol_named(&root, "Resistor").child("pin_numbers").is_some());
        assert!(symbol_named(&root, "Integrated Circuit").child("pin_numbers").is_none());
        let chip = symbol_named(&root, "Integrated Circuit");
        assert!(!pin_numbered(chip, "1").child("number").unwrap().has_flag("hide"));
        // Pin names are hidden on every builtin pin.
        assert!(pin_numbered(symbol_named(&root, "Diode"), "1")
            .child("name")
            .unwrap()
            .child("effects")
            .unwrap()
            .has_flag("hide"));
    }

    #[test]
    fn overbar_names_go_out_as_kicad_braces_and_come_back() {
        let mut def = builtin_symbols().remove(0);
        def.pins.clear();
        def.graphics.push(SymGraphic::Text {
            pos: [0.0, 0.0],
            text: "R\\E\\S\\E\\T\\".into(),
            size: 2.0,
            align: TextAlign::CenterCenter,
            style: None,
            part: 0,
            rot: 0,
            upright: false,
        });
        def.pins.push(PinDef {
            number: "1".into(),
            name: "D\\T\\R\\".into(),
            ptype: PinType::Passive,
            pos: [0.0, 0.0],
            len: 1.0,
            dir: 0,
            show_number: true,
            show_name: true,
            part: 0,
        });
        let text = write_sym_lib(std::slice::from_ref(&def));
        assert!(text.contains("~{DTR}"), "pin name in KiCad braces");
        assert!(text.contains("~{RESET}"), "text in KiCad braces");
        let back = crate::interop::kicad::sym::read_lib(&text).expect("written text reads back").value;
        let d = back.iter().find(|d| d.name == def.name).expect("symbol back");
        assert_eq!(d.pins[0].name, "D\\T\\R\\");
        assert!(d
            .graphics
            .iter()
            .any(|g| matches!(g, SymGraphic::Text { text, .. } if text == "R\\E\\S\\E\\T\\")));
    }

    #[test]
    fn electrical_types_map_to_kicad_keywords() {
        let mut def = builtin_symbols().remove(0);
        def.pins.clear();
        let kinds = [
            (PinType::Input, "input"),
            (PinType::Output, "output"),
            (PinType::Bidirectional, "bidirectional"),
            (PinType::Passive, "passive"),
            (PinType::Power, "power_in"),
            (PinType::OpenCollector, "open_collector"),
            (PinType::OpenEmitter, "open_emitter"),
            (PinType::HiZ, "tri_state"),
        ];
        for (i, (t, _)) in kinds.iter().enumerate() {
            def.pins.push(PinDef {
                number: (i + 1).to_string(),
                name: "P".into(),
                ptype: *t,
                pos: [0.0, 0.0],
                len: 1.0,
                dir: 0,
                show_number: true,
                show_name: true,
                part: 0,
            });
        }
        let root = parse(&write_sym_lib(std::slice::from_ref(&def)));
        let sym = symbol_named(&root, &def.name);
        for (i, (_, want)) in kinds.iter().enumerate() {
            assert_eq!(pin_numbered(sym, &(i + 1).to_string()).arg(0), Some(*want));
        }
    }

    #[test]
    fn graphics_keep_their_shapes_and_text_uses_value_variable() {
        let root = parse(&write_sym_lib(&builtin_symbols()));
        let res = symbol_named(&root, "Resistor");
        let unit0 = res.children("symbol").find(|u| u.arg(0) == Some("Resistor_0_1")).unwrap();
        assert!(unit0.children("polyline").count() >= 1);
        let power = symbol_named(&root, "Power Port");
        let text = power.children("symbol").flat_map(|u| u.children("text")).next().unwrap();
        assert_eq!(text.arg(0), Some("${VALUE}"));
        let diode = symbol_named(&root, "Diode");
        let poly = diode
            .children("symbol")
            .flat_map(|u| u.children("polyline"))
            .find(|p| p.child("fill").and_then(|f| f.child("type")).and_then(|t| t.arg(0)) == Some("outline"));
        assert!(poly.is_some(), "the filled triangle keeps its fill");
        // Thick strokes are wider than the line stroke.
        assert!(stroke_mm(SymStroke::Thick16) > stroke_mm(SymStroke::Line));
    }

    #[test]
    fn multi_part_symbols_get_one_unit_per_part_and_shared_pins_in_unit_zero() {
        let mut def = builtin_symbols().remove(4); // Integrated Circuit
        def.name = "Quad".into();
        def.parts = 2;
        let mk = |n: &str, part: u8| PinDef {
            number: n.into(),
            name: "P".into(),
            ptype: PinType::Input,
            pos: [-40.0, 0.0],
            len: 10.0,
            dir: 0,
            show_number: true,
            show_name: false,
            part,
        };
        def.pins = vec![mk("1", 1), mk("2", 2), mk("3", 0)];
        let root = parse(&write_sym_lib(std::slice::from_ref(&def)));
        let sym = symbol_named(&root, "Quad");
        let names: Vec<&str> = sym.children("symbol").filter_map(|u| u.arg(0)).collect();
        assert_eq!(names, ["Quad_0_1", "Quad_1_1", "Quad_2_1"]);
        let unit_pins = |n: &str| -> Vec<String> {
            sym.children("symbol")
                .find(|u| u.arg(0) == Some(n))
                .unwrap()
                .children("pin")
                .map(|p| p.child("number").unwrap().arg(0).unwrap().to_string())
                .collect()
        };
        assert_eq!(unit_pins("Quad_0_1"), ["3"]);
        assert_eq!(unit_pins("Quad_1_1"), ["1"]);
        assert_eq!(unit_pins("Quad_2_1"), ["2"]);
    }

    #[test]
    fn power_flag_and_custom_symbol_writes_polygon_closed_and_arc() {
        let mut def = builtin_symbols().remove(5); // Ground Port
        assert_eq!(def.power, Some(PowerStyle::Ground));
        def.graphics.push(SymGraphic::Arc {
            c: [0.0, 0.0],
            r: 10.0,
            start_deg: 0.0,
            end_deg: 90.0,
            style: Default::default(),
        });
        def.graphics.push(SymGraphic::Polygon {
            pts: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]],
            filled: false,
            style: Default::default(),
        });
        let root = parse(&write_sym_lib(std::slice::from_ref(&def)));
        let sym = symbol_named(&root, "Ground Port");
        assert!(sym.child("power").is_some());
        let u0 = sym.children("symbol").find(|u| u.arg(0) == Some("Ground Port_0_1")).unwrap();
        assert!(u0.children("arc").count() == 1);
        let poly = u0.children("polyline").last().unwrap();
        let pts = poly.child("pts").unwrap();
        assert_eq!(pts.items().len() - 1, 4, "three points plus the closing repeat");
    }

    #[test]
    fn builtin_footprints_parse_back_with_pads_and_attributes() {
        let defs = builtin_footprints();
        let texts: Vec<String> = defs.iter().map(write_fp).collect();
        for (d, t) in defs.iter().zip(&texts) {
            let root = parse(t);
            assert_eq!(root.head(), Some("footprint"), "{}", d.name);
            assert_eq!(root.arg(0), Some(d.name.as_str()));
            assert_eq!(root.children("pad").count(), d.pads.len() + d.npth.len(), "{} pads", d.name);
        }
        let by_name = |n: &str| parse(&texts[defs.iter().position(|d| d.name == n).unwrap()]);
        // Attributes: through-hole parts say so, SMD parts say smd.
        assert_eq!(by_name("DIP-8").child("attr").unwrap().arg(0), Some("through_hole"));
        assert_eq!(by_name("RES-0603").child("attr").unwrap().arg(0), Some("smd"));
        // Pads of the resistor: size and position in mm, y down.
        let res = by_name("RES-0603");
        let p1 = res.children("pad").next().unwrap();
        assert_eq!(p1.arg(0), Some("1"));
        assert_eq!(p1.arg(1), Some("smd"));
        assert_eq!(p1.arg(2), Some("rect"));
        assert_eq!(p1.child("at").unwrap().arg_num(0), Some(-0.8));
        assert_eq!(p1.child("size").unwrap().arg_num(1), Some(0.95));
        assert!(p1.child("drill").is_none());
        // DIP-8: pin 1 is square, the rest round, all with a drill; the first pad has the 0.8 mm hole.
        let dip = by_name("DIP-8");
        let dp: Vec<&Sx> = dip.children("pad").collect();
        assert_eq!(dp[0].arg(2), Some("rect"));
        assert_eq!(dp[1].arg(2), Some("circle"));
        assert_eq!(dp[0].child("drill").unwrap().arg_num(0), Some(0.8));
        assert_eq!(dp[0].arg(1), Some("thru_hole"));
        assert_eq!(dp[0].child("layers").unwrap().args().len(), 2);
        // The key switch has a non-plated hole with an empty number.
        let key = by_name("KEY-SWITCH");
        let npth: Vec<&Sx> = key.children("pad").filter(|p| p.arg(1) == Some("np_thru_hole")).collect();
        assert_eq!(npth.len(), 1);
        assert_eq!(npth[0].arg(0), Some(""));
        assert_eq!(npth[0].child("drill").unwrap().arg_num(0), Some(4.0));
        // Courtyard and reference designator placement.
        assert!(key.children("fp_rect").any(|r| r.child("layer").and_then(|x| x.arg(0)) == Some("F.CrtYd")));
        let refp = key.children("property").find(|p| p.arg(0) == Some("Reference")).unwrap();
        assert!(
            !refp.child("effects").map(|e| e.has_flag("hide")).unwrap_or(false),
            "KEY-SWITCH shows its designator"
        );
    }

    #[test]
    fn graphics_keep_layers_and_shapes() {
        let root = parse(&write_fp(&builtin_footprints().into_iter().find(|d| d.name == "KEY-SWITCH").unwrap()));
        let layers: Vec<&str> = root.children("fp_line").filter_map(|l| l.child("layer").and_then(|x| x.arg(0))).collect();
        assert!(!layers.is_empty() && layers.iter().all(|l| *l == "F.SilkS"));
        let circle = root.children("fp_circle").next().unwrap();
        assert_eq!(circle.child("center").unwrap().arg_num(0), Some(0.0));
        assert_eq!(circle.child("end").unwrap().arg_num(0), Some(2.4));
        assert_eq!(circle.child("fill").unwrap().arg(0), Some("no"));
    }

    #[test]
    fn custom_pads_slots_and_margins_are_written() {
        let mut d = FootprintDef {
            layers: Default::default(),
            name: "CUSTOM".into(),
            ..Default::default()
        };
        d.pads.push(PadDef {
            number: "1".into(),
            pos: [Nm::from_mm(1.0), Nm::from_mm(-1.0)],
            size: [Nm::from_mm(1.0), Nm::from_mm(0.5)],
            shape: PadShape::Rect,
            corner_radius: Nm::from_mm(0.125),
            hole: Nm::from_mm(1.0),
            layers: PadLayers::Through,
            rot_deg: 90.0,
            paste: false,
            mask_expansion: Nm::from_mm(0.05),
            paste_expansion: Some(Nm::from_mm(-0.1)),
            stack: None,
            custom: vec![],
            slot: Nm::from_mm(2.0),
            ..Default::default()
        });
        d.pads.push(PadDef {
            number: "2".into(),
            size: [Nm::from_mm(1.0), Nm::from_mm(1.0)],
            custom: vec![[Nm::ZERO, Nm::ZERO], [Nm::from_mm(1.0), Nm::ZERO], [Nm::from_mm(0.5), Nm::from_mm(1.0)]],
            ..Default::default()
        });
        let root = parse(&write_fp(&d));
        let p1 = root.children("pad").next().unwrap();
        assert_eq!(p1.child("at").unwrap().arg_num(2), Some(90.0));
        assert_eq!(p1.child("drill").unwrap().arg(0), Some("oval"));
        assert_eq!(p1.child("drill").unwrap().arg_num(1), Some(2.0));
        assert_eq!(p1.child("roundrect_rratio").unwrap().arg_num(0), Some(0.25));
        assert_eq!(p1.child("solder_mask_margin").unwrap().arg_num(0), Some(0.05));
        assert_eq!(p1.child("solder_paste_margin").unwrap().arg_num(0), Some(-0.1));
        assert_eq!(p1.child("layers").unwrap().args().len(), 2, "through pads: *.Cu and *.Mask");
        let p2 = root.children("pad").nth(1).unwrap();
        assert_eq!(p2.arg(2), Some("custom"));
        let prim = p2.child("primitives").unwrap();
        assert!(prim.child("gr_poly").unwrap().child("pts").unwrap().items().len() == 4);
        assert_eq!(p2.child("options").unwrap().child("anchor").unwrap().arg(0), Some("rect"));
    }

    #[test]
    fn unsupported_parts_are_reported_not_hidden() {
        let mut d = FootprintDef {
            layers: Default::default(),
            name: "W".into(),
            ..Default::default()
        };
        d.pads.push(PadDef {
            number: "1".into(),
            stack: Some(PadStack {
                inner: (PadShape::Round, [Nm::from_mm(1.0); 2]),
                bottom: (PadShape::Rect, [Nm::from_mm(1.0); 2]),
                remove_unused_inner: false,
            }),
            ..Default::default()
        });
        d.graphics.push(FpGraphic::Line {
            layer: Layer::Mechanical(12),
            a: [Nm::ZERO; 2],
            b: [Nm::from_mm(1.0); 2],
            width: Nm::from_mm(0.1),
        });
        d.bodies.push(crate::model::Body3d {
            kind: crate::model::BodyKind::Box,
            offset: [Nm::ZERO; 2],
            size: [Nm::from_mm(1.0); 2],
            height: Nm::from_mm(1.0),
            standoff: Nm::ZERO,
            color: [0; 3],
            alpha: 255,
        });
        let out = write_fp_checked(&d);
        assert_eq!(out.warnings.len(), 3, "{:?}", out.warnings);
        assert!(out.warnings.iter().any(|w| w.contains("pad stack")));
        assert!(out.warnings.iter().any(|w| w.contains("Mechanical 12")));
        assert!(out.warnings.iter().any(|w| w.contains("3D body")));
    }

    #[test]
    fn library_export_writes_files_and_table_snippets() {
        let dir = std::env::temp_dir().join(format!("pcbcraft-f9-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let syms = builtin_symbols();
        let fps = builtin_footprints();
        let out = export_library(&dir, "PCBCraft Parts", &syms, &fps).unwrap().value;
        assert_eq!(out.footprint_files.len(), fps.len());
        let sym_text = std::fs::read_to_string(&out.symbol_lib).unwrap();
        assert_eq!(parse(&sym_text).children("symbol").count(), syms.len());
        for p in &out.footprint_files {
            assert!(p.extension().is_some_and(|e| e == "kicad_mod"));
            assert!(parse(&std::fs::read_to_string(p).unwrap()).head() == Some("footprint"));
        }
        let sym_table = parse(&out.sym_table_snippet);
        assert_eq!(sym_table.head(), Some("sym_lib_table"));
        assert_eq!(sym_table.child("lib").unwrap().value("name"), Some("PCBCraft_Parts"));
        assert!(sym_table.child("lib").unwrap().value("uri").unwrap().ends_with("PCBCraft_Parts.kicad_sym"));
        let fp_table = parse(&out.fp_table_snippet);
        assert_eq!(fp_table.head(), Some("fp_lib_table"));
        assert!(fp_table.child("lib").unwrap().value("uri").unwrap().ends_with("PCBCraft_Parts.pretty"));
        assert!(dir.join("sym-lib-table.snippet").exists() && dir.join("fp-lib-table.snippet").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
