//! `.kicad_mod` footprints → `FootprintDef`. Clean-room: written from the public
//! KiCad file-format documentation (footprint section) and checked against installed library files.
//!
//! Conventions: KiCad footprints are in millimetres with Y down, like PCBCraft footprints, so nothing is
//! flipped. A slot is stored the way PCBCraft keeps it: `hole` is the slot width and `slot` its total
//! length along the pad's x axis. A vertical oval drill becomes a quarter turn of the pad, with the copper
//! size swapped so the copper stays where it was. What the model has no field for (text, copper zones,
//! dimensions, chamfers, thermal relief, per-pad clearance, pin function and type, drill offsets) is
//! dropped and reported in the warnings, grouped by kind (the text before the first colon).

use std::collections::BTreeMap;

use crate::interop::sexpr::{self, Sx};
use crate::interop::Imported;
use crate::model::{FootprintDef, FpGraphic, Layer, ModelRef, PadDef, PadLayers, PadShape};
use crate::units::{Nm, Pt};

type V2 = [f64; 2];

/// Stroke width used when a line has none (KiCad writes 0 for "default").
const DEFAULT_LINE_MM: f64 = 0.12;
/// Margin added around pads and graphics when a footprint has no courtyard.
const FALLBACK_MARGIN_MM: f64 = 0.25;

/// Heads whose content the model does not keep and that need no warning.
const SILENT: [&str; 25] = [
    "version",
    "generator",
    "generator_version",
    "layer",
    "descr",
    "tags",
    "duplicate_pad_numbers_are_jumpers",
    "embedded_fonts",
    "uuid",
    "group",
    "private_layers",
    "solder_mask_margin",
    "solder_paste_margin",
    "solder_paste_margin_ratio",
    "clearance",
    "zone_connect",
    "tedit",
    "tstamp",
    "path",
    "at",
    "autoplace_cost90",
    "autoplace_cost180",
    "locked",
    // KiCad 8+ board footprints of a hierarchical sheet: the sheet's name and file.
    "sheetname",
    "sheetfile",
];

/// One footprint file. `name` is used when the file has no name of its own.
pub fn read(text: &str, name: &str) -> Result<Imported<FootprintDef>, String> {
    let root = sexpr::parse(text)?;
    let head = root.head().unwrap_or("");
    if head != "footprint" && head != "module" {
        return Err(format!("not a footprint file (top-level '{head}')"));
    }
    let name = root.arg(0).filter(|s| !s.is_empty()).unwrap_or(name).to_string();
    let mut def = FootprintDef {
        layers: Default::default(),
        name,
        ..FootprintDef::default()
    };
    let mut parts = Parts::default();
    let mut attrs: Vec<&str> = vec![];

    for c in root.args() {
        match c.head() {
            Some("pad") => match read_pad(c, &root, &mut parts.notes) {
                PadItem::Copper(p) => {
                    grow_all(&mut parts.fallback, &pad_corners(&p));
                    def.pads.push(p);
                }
                PadItem::NonPlated(pos, d) => {
                    let r = d.mm64() / 2.0;
                    let (x, y) = (pos[0].mm64(), pos[1].mm64());
                    grow_all(&mut parts.fallback, &[[x - r, y - r], [x + r, y + r]]);
                    def.npth.push((pos, d));
                }
            },
            Some("fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_poly") => read_graphic(c, &mut parts),
            Some("fp_text" | "property") => read_text(c, &mut def, &mut parts.notes),
            Some("model") => {
                let off = xyz(c, "offset").unwrap_or([0.0; 3]);
                let rot = xyz(c, "rotate").unwrap_or([0.0; 3]);
                let scale = xyz(c, "scale").map_or(1.0, |s| s[0]);
                def.models.push(ModelRef {
                    path: c.arg(0).unwrap_or("").to_string(),
                    offset: off.map(Nm::from_mm),
                    rot_deg: rot.map(|r| r as f32),
                    scale: scale as f32,
                });
            }
            Some("attr") => attrs.extend(c.args().iter().filter_map(|a| a.text())),
            Some("net_tie_pad_groups") => {
                for a in c.args() {
                    if let Some(t) = a.text() {
                        let g: Vec<String> = t.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect();
                        if !g.is_empty() {
                            def.net_ties.push(g);
                        }
                    }
                }
            }
            Some("zone") => parts.notes.add("zone", "copper zone in the footprint dropped"),
            Some("dimension") => parts.notes.add("dimension", "dimension in the footprint dropped"),
            Some("fp_text_box") => parts.notes.add("text", "text box in the footprint dropped"),
            Some("point") => parts.notes.add("marker", "reference point marker dropped"),
            Some(other) if !SILENT.contains(&other) => parts.notes.add("unsupported", format!("'{other}' dropped")),
            _ => {}
        }
    }

    // Courtyard: the F.CrtYd / B.CrtYd outlines; without them, the pads and graphics plus a margin.
    match (parts.crt, parts.fallback) {
        (Some(b), _) => def.courtyard = [nm([b[0], b[1]]), nm([b[2], b[3]])],
        (None, Some(b)) => {
            parts.notes.add("courtyard", "no courtyard in the file, estimated from pads and graphics");
            let m = FALLBACK_MARGIN_MM;
            def.courtyard = [nm([b[0] - m, b[1] - m]), nm([b[2] + m, b[3] + m])];
            def.courtyard_estimated = true;
        }
        (None, None) => parts.notes.add("courtyard", "no courtyard and nothing to measure"),
    }

    def.graphics = parts.graphics;
    let desc = root.child("descr").and_then(|d| d.arg(0)).unwrap_or("").to_string();
    let flags: Vec<&str> = attrs
        .iter()
        .filter_map(|a| match *a {
            "board_only" => Some("board only"),
            "exclude_from_bom" => Some("excluded from BOM"),
            "exclude_from_pos_files" => Some("excluded from position files"),
            _ => None,
        })
        .collect();
    def.description = match (desc.is_empty(), flags.is_empty()) {
        (_, true) => desc,
        (true, false) => format!("[{}]", flags.join(", ")),
        (false, false) => format!("{desc} [{}]", flags.join(", ")),
    };

    let mut imp = Imported::new(def);
    imp.warnings = parts.notes.finish();
    Ok(imp)
}

// ---------------------------------------------------------------- warnings and small helpers

/// Warnings are grouped by kind, so a library with hundreds of the same problem gives one line each.
#[derive(Default)]
struct Notes {
    kinds: BTreeMap<&'static str, (usize, String)>,
}

impl Notes {
    fn add(&mut self, kind: &'static str, detail: impl Into<String>) {
        self.kinds.entry(kind).or_insert_with(|| (0, detail.into())).0 += 1;
    }

    fn finish(self) -> Vec<String> {
        self.kinds
            .into_iter()
            .map(|(kind, (n, detail))| {
                if n == 1 {
                    format!("{kind}: {detail}")
                } else {
                    format!("{kind}: {detail} (and {} more)", n - 1)
                }
            })
            .collect()
    }
}

/// Everything collected while reading the items of one footprint.
#[derive(Default)]
struct Parts {
    notes: Notes,
    graphics: Vec<FpGraphic>,
    /// Bounding box of the F.CrtYd / B.CrtYd outlines (mm: min x, min y, max x, max y).
    crt: Option<[f64; 4]>,
    /// Bounding box of pads and graphics, for footprints without a courtyard.
    fallback: Option<[f64; 4]>,
}

fn nm(v: V2) -> Pt {
    [Nm::from_mm(v[0]), Nm::from_mm(v[1])]
}

fn dist(a: V2, b: V2) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn grow(bb: &mut Option<[f64; 4]>, p: V2) {
    let b = bb.get_or_insert([p[0], p[1], p[0], p[1]]);
    b[0] = b[0].min(p[0]);
    b[1] = b[1].min(p[1]);
    b[2] = b[2].max(p[0]);
    b[3] = b[3].max(p[1]);
}

fn grow_all(bb: &mut Option<[f64; 4]>, pts: &[V2]) {
    for p in pts {
        grow(bb, *p);
    }
}

/// Position and angle of an item's `(at x y [angle])`.
fn at(c: &Sx) -> (V2, f64) {
    let a = c.child("at");
    let num = |i| a.and_then(|a| a.arg_num(i)).unwrap_or(0.0);
    ([num(0), num(1)], num(2))
}

fn point(c: &Sx, name: &str) -> Option<V2> {
    c.xy(name).map(|(x, y)| [x, y])
}

/// The `(xy x y)` items of a `(pts ...)` list.
fn points(pts: &Sx) -> Vec<V2> {
    pts.children("xy").filter_map(|p| Some([p.arg_num(0)?, p.arg_num(1)?])).collect()
}

fn xyz(c: &Sx, name: &str) -> Option<[f64; 3]> {
    let v = c.child(name)?.child("xyz")?;
    Some([v.arg_num(0)?, v.arg_num(1)?, v.arg_num(2)?])
}

fn stroke_width(c: &Sx) -> f64 {
    let w = c
        .child("stroke")
        .and_then(|s| s.value_num("width"))
        .or_else(|| c.value_num("width"))
        .unwrap_or(0.0);
    if w > 0.0 {
        w
    } else {
        DEFAULT_LINE_MM
    }
}

/// `(effects (hide yes))`, `(hide yes)`, or the old bare `hide` flag.
fn hidden(c: &Sx) -> bool {
    let yes = |s: &Sx| s.has_flag("hide") || s.value("hide") == Some("yes");
    yes(c) || c.child("effects").is_some_and(yes)
}

/// Board layer of a footprint graphic. F.Fab and B.Fab are the Top and Bottom Assembly layers.
/// Courtyard layers are handled before this is asked.
fn layer_of(name: &str) -> Option<Layer> {
    Some(match name {
        "F.Cu" => Layer::Top,
        "B.Cu" => Layer::Bottom,
        "F.SilkS" => Layer::TopOverlay,
        "B.SilkS" => Layer::BottomOverlay,
        "F.Paste" => Layer::TopPaste,
        "B.Paste" => Layer::BottomPaste,
        "F.Mask" => Layer::TopSolder,
        "B.Mask" => Layer::BottomSolder,
        "F.Fab" => Layer::AssemblyTop,
        "B.Fab" => Layer::AssemblyBottom,
        _ => return None,
    })
}

fn ring(c: V2, r: f64, n: usize) -> Vec<V2> {
    arc_points(c, r, 0.0, 360.0, n)
}

/// Points along an arc from `s` to `e` (degrees, increasing angle in the file's Y-down frame).
fn arc_points(c: V2, r: f64, s: f64, e: f64, n: usize) -> Vec<V2> {
    (0..=n)
        .map(|i| {
            let t = (s + (e - s) * i as f64 / n as f64).to_radians();
            [c[0] + r * t.cos(), c[1] + r * t.sin()]
        })
        .collect()
}

/// Centre, radius and start/end angles of the arc from `a` through `m` to `b`. The end angle is
/// `start + sweep` (sweep in 0..360, so a drawn arc always runs counter-clockwise from start to end).
/// None when the three points lie on one line.
fn arc_from_3(a: V2, m: V2, b: V2) -> Option<(V2, f64, f64, f64)> {
    let d = 2.0 * (a[0] * (m[1] - b[1]) + m[0] * (b[1] - a[1]) + b[0] * (a[1] - m[1]));
    if d.abs() < 1e-12 {
        return None;
    }
    let sq = |p: V2| p[0] * p[0] + p[1] * p[1];
    let (a2, m2, b2) = (sq(a), sq(m), sq(b));
    let u = [
        (a2 * (m[1] - b[1]) + m2 * (b[1] - a[1]) + b2 * (a[1] - m[1])) / d,
        (a2 * (b[0] - m[0]) + m2 * (a[0] - b[0]) + b2 * (m[0] - a[0])) / d,
    ];
    let r = dist(a, u);
    let ang = |p: V2| (p[1] - u[1]).atan2(p[0] - u[0]).to_degrees();
    let (sa, sm, sb) = (ang(a), ang(m), ang(b));
    let sweep_ab = (sb - sa).rem_euclid(360.0);
    if (sm - sa).rem_euclid(360.0) <= sweep_ab {
        let s0 = sa.rem_euclid(360.0);
        Some((u, r, s0, s0 + sweep_ab))
    } else {
        let s0 = sb.rem_euclid(360.0);
        Some((u, r, s0, s0 + (sa - sb).rem_euclid(360.0)))
    }
}

fn convex_hull(mut p: Vec<V2>) -> Vec<V2> {
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let cross = |o: V2, a: V2, b: V2| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut hull: Vec<V2> = Vec::with_capacity(2 * p.len());
    for &q in p.iter().chain(p.iter().rev().skip(1)) {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0.0 {
            hull.pop();
        }
        hull.push(q);
    }
    hull.pop();
    hull
}

fn bbox_size(pts: &[V2]) -> V2 {
    let mut b = None;
    grow_all(&mut b, pts);
    b.map_or([0.0, 0.0], |b| [b[2] - b[0], b[3] - b[1]])
}

/// The four corners of a pad's copper box (its rotation applied), for the courtyard estimate.
fn pad_corners(p: &PadDef) -> [V2; 4] {
    let (hx, hy) = (p.size[0].mm64() / 2.0, p.size[1].mm64() / 2.0);
    let rad = f64::from(p.rot_deg).to_radians();
    let (s, c) = (rad.sin(), rad.cos());
    let (cx, cy) = (p.pos[0].mm64(), p.pos[1].mm64());
    [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)].map(|(x, y)| [cx + x * c - y * s, cy + x * s + y * c])
}

fn graphic_points(g: &FpGraphic) -> Vec<V2> {
    let m = |p: &Pt| [p[0].mm64(), p[1].mm64()];
    match g {
        FpGraphic::Rect { .. } => g.primitives().iter().flat_map(graphic_points).collect(),
        FpGraphic::Line { a, b, .. } => vec![m(a), m(b)],
        FpGraphic::Circle { c, r, .. } => ring(m(c), r.mm64(), 32),
        FpGraphic::Arc { c, r, start_deg, end_deg, .. } => arc_points(m(c), r.mm64(), f64::from(*start_deg), f64::from(*end_deg), 24),
    }
}

// ---------------------------------------------------------------- graphics and text

/// fp_line, fp_rect, fp_circle, fp_arc or fp_poly. Courtyard outlines only widen the courtyard box.
fn read_graphic(c: &Sx, parts: &mut Parts) {
    let head = c.head().unwrap_or("");
    let layer_name = c.child("layer").and_then(|l| l.arg(0)).unwrap_or("");
    let crtyd = matches!(layer_name, "F.CrtYd" | "B.CrtYd");
    let layer = match layer_of(layer_name) {
        Some(l) => l,
        // Placeholder: courtyard outlines are not kept as graphics.
        None if crtyd => Layer::TopOverlay,
        None if layer_name == "Edge.Cuts" => {
            parts.notes.add("edge", "board outline in a footprint dropped");
            return;
        }
        None => {
            parts.notes.add("layer", format!("graphic on layer '{layer_name}' dropped"));
            return;
        }
    };
    if head != "fp_line" && c.child("fill").and_then(|f| f.arg(0)).is_some_and(|f| f == "solid" || f == "yes") {
        parts.notes.add("fill", format!("filled {head} drawn as an outline"));
    }
    let width = Nm::from_mm(stroke_width(c));
    let mut geo: Vec<FpGraphic> = vec![];
    match head {
        "fp_line" => {
            if let (Some(a), Some(b)) = (point(c, "start"), point(c, "end")) {
                geo.push(FpGraphic::Line {
                    layer,
                    a: nm(a),
                    b: nm(b),
                    width,
                });
            }
        }
        "fp_rect" => {
            if let (Some(s), Some(e)) = (point(c, "start"), point(c, "end")) {
                let k = [[s[0], s[1]], [e[0], s[1]], [e[0], e[1]], [s[0], e[1]]];
                for i in 0..4 {
                    geo.push(FpGraphic::Line {
                        layer,
                        a: nm(k[i]),
                        b: nm(k[(i + 1) % 4]),
                        width,
                    });
                }
            }
        }
        "fp_circle" => {
            if let (Some(ce), Some(e)) = (point(c, "center"), point(c, "end")) {
                geo.push(FpGraphic::Circle {
                    layer,
                    c: nm(ce),
                    r: Nm::from_mm(dist(ce, e)),
                    width,
                });
            }
        }
        "fp_arc" => {
            if let (Some(s), Some(m), Some(e)) = (point(c, "start"), point(c, "mid"), point(c, "end")) {
                match arc_from_3(s, m, e) {
                    Some((ce, r, a0, a1)) => geo.push(FpGraphic::Arc {
                        layer,
                        c: nm(ce),
                        r: Nm::from_mm(r),
                        start_deg: a0 as f32,
                        end_deg: a1 as f32,
                        width,
                    }),
                    None => parts.notes.add("graphic", "arc whose three points lie on one line dropped"),
                }
            } else if let (Some(ce), Some(s), Some(ang)) = (point(c, "start"), point(c, "end"), c.value_num("angle")) {
                // Old form: centre, start point and sweep angle. The sign is taken as the file has it
                // (positive = counter-clockwise in the Y-down frame); not checked against KiCad output.
                parts
                    .notes
                    .add("graphic", "old fp_arc (centre, start, angle) read with the file's sign convention");
                let a0 = (s[1] - ce[1]).atan2(s[0] - ce[0]).to_degrees();
                let (s0, s1) = if ang >= 0.0 { (a0, a0 + ang) } else { (a0 + ang, a0) };
                geo.push(FpGraphic::Arc {
                    layer,
                    c: nm(ce),
                    r: Nm::from_mm(dist(ce, s)),
                    start_deg: s0 as f32,
                    end_deg: s1 as f32,
                    width,
                });
            }
        }
        "fp_poly" => {
            let pts = c.child("pts").map(points).unwrap_or_default();
            if pts.len() >= 2 {
                for i in 0..pts.len() {
                    geo.push(FpGraphic::Line {
                        layer,
                        a: nm(pts[i]),
                        b: nm(pts[(i + 1) % pts.len()]),
                        width,
                    });
                }
            }
        }
        _ => {}
    }
    for g in geo {
        let pts = graphic_points(&g);
        grow_all(&mut parts.fallback, &pts);
        if crtyd {
            grow_all(&mut parts.crt, &pts);
        } else {
            parts.graphics.push(g);
        }
    }
}

/// Texts: the modern `(property "Reference" "REF**" ...)` and the old `(fp_text reference "REF**" ...)`
/// have the same shape. Only the reference designator is kept (its visibility and prefix).
fn read_text(c: &Sx, def: &mut FootprintDef, notes: &mut Notes) {
    let kind = c.arg(0).unwrap_or("").to_ascii_lowercase();
    let text = c.arg(1).unwrap_or("");
    match kind.as_str() {
        "reference" => {
            def.show_designator = !hidden(c);
            let p: String = text.chars().take_while(|ch| ch.is_ascii_alphabetic()).collect();
            def.prefix = if p == "REF" { String::new() } else { p };
        }
        // Free texts of the footprint come through on their layer; `${REFERENCE}` and `${VALUE}` become the
        // designator and value placeholders (other `${...}` variables stay as written, see the project import).
        "user" => {
            let layer = c
                .child("layer")
                .and_then(|l| l.arg(0))
                .and_then(|n| layer_of(n).or_else(|| crate::interop::kicad::project::kicad_layer(n)));
            let Some(layer) = layer else {
                notes.add("text", format!("text '{text}' on an unsupported layer dropped"));
                return;
            };
            let Some(at) = point(c, "at") else { return };
            let size = c
                .child("effects")
                .and_then(|e| e.child("font"))
                .and_then(|f| f.child("size"))
                .and_then(|s| s.arg_num(0))
                .unwrap_or(1.0);
            let rot = c.child("at").and_then(|a| a.arg_num(2)).unwrap_or(0.0);
            let text = text
                .replace("${REFERENCE}", crate::model::DESIGNATOR_TOKEN)
                .replace("${VALUE}", crate::model::VALUE_TOKEN);
            def.texts.push(crate::model::FpText {
                layer,
                pos: nm(at),
                text,
                height: Nm::from_mm(size),
                rot_deg: rot as f32,
                style: None,
            });
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- pads

enum PadItem {
    Copper(PadDef),
    /// Non-plated hole: centre and diameter.
    NonPlated(Pt, Nm),
}

#[derive(Clone, Copy)]
struct Drill {
    /// Round drill diameter, or the slot width.
    dia: f64,
    /// Slot length along the pad x axis (0 for round holes).
    slot: f64,
    /// The oval drill is longer along the pad's y axis.
    vertical: bool,
}

/// `(drill d)` or `(drill oval w h)`.
fn read_drill(c: &Sx, notes: &mut Notes) -> Option<Drill> {
    let d = c.child("drill")?;
    if d.child("offset").is_some() {
        notes.add("drill", "drill offset ignored");
    }
    if d.arg(0) == Some("oval") {
        let (w, h) = (d.arg_num(1)?, d.arg_num(2)?);
        Some(if (w - h).abs() < 1e-9 {
            Drill {
                dia: w,
                slot: 0.0,
                vertical: false,
            }
        } else if w > h {
            Drill {
                dia: h,
                slot: w,
                vertical: false,
            }
        } else {
            Drill {
                dia: w,
                slot: h,
                vertical: true,
            }
        })
    } else {
        Some(Drill {
            dia: d.arg_num(0)?,
            slot: 0.0,
            vertical: false,
        })
    }
}

/// The outline of a custom pad from its primitives (pad-relative, unrotated). One primitive is used as it
/// is; several are merged into their convex hull (an approximation). Empty when there are none.
fn custom_outline(c: &Sx, notes: &mut Notes, number: &str) -> Vec<V2> {
    let mut shapes: Vec<Vec<V2>> = vec![];
    for p in c.child("primitives").map_or(&[][..], |p| p.args()) {
        match p.head() {
            Some("gr_poly") => {
                let pts = p.child("pts").map(points).unwrap_or_default();
                if pts.len() >= 3 {
                    shapes.push(pts);
                }
            }
            Some("gr_rect") => {
                if let (Some(s), Some(e)) = (point(p, "start"), point(p, "end")) {
                    shapes.push(vec![[s[0], s[1]], [e[0], s[1]], [e[0], e[1]], [s[0], e[1]]]);
                }
            }
            Some("gr_circle") => {
                if let (Some(ce), Some(e)) = (point(p, "center"), point(p, "end")) {
                    shapes.push(ring(ce, dist(ce, e), 32));
                }
            }
            Some(other) => notes.add("custom", format!("primitive '{other}' dropped (pad {number})")),
            None => {}
        }
    }
    match shapes.len() {
        0 => vec![],
        1 => shapes.remove(0),
        n => {
            notes.add("outline", format!("{n} primitives of pad {number} merged into their convex hull"));
            convex_hull(shapes.concat())
        }
    }
}

fn read_pad(c: &Sx, root: &Sx, notes: &mut Notes) -> PadItem {
    let number = c.arg(0).unwrap_or("").to_string();
    let kind = c.arg(1).unwrap_or("smd");
    let shape_name = c.arg(2).unwrap_or("rect");
    let (pos, angle) = at(c);
    let mut size = c
        .child("size")
        .map_or([1.0, 1.0], |s| [s.arg_num(0).unwrap_or(1.0), s.arg_num(1).unwrap_or(1.0)]);
    let drill = read_drill(c, notes);

    if kind == "np_thru_hole" {
        if drill.is_some_and(|d| d.slot > 0.0) {
            notes.add("npth", "oval non-plated hole approximated by its smaller side");
        }
        if !number.is_empty() {
            notes.add("npth", "non-plated pad with a number kept as a plain hole");
        }
        let d = drill.map_or(size[0], |d| d.dia);
        return PadItem::NonPlated(nm(pos), Nm::from_mm(d));
    }

    // Copper layers and paste.
    let (mut front, mut back, mut paste) = (false, false, false);
    match c.child("layers") {
        Some(ls) => {
            for l in ls.args() {
                match l.text() {
                    Some("*.Cu") => (front, back) = (true, true),
                    Some("F.Cu") => front = true,
                    Some("B.Cu") => back = true,
                    Some("*.Paste" | "F.Paste" | "B.Paste") => paste = true,
                    _ => {}
                }
            }
        }
        None => (front, back) = (true, kind == "thru_hole"),
    }
    let layers = if kind == "thru_hole" {
        PadLayers::Through
    } else if front && back {
        notes.add("layers", "smd pad on both copper layers kept as through copper without a drill");
        PadLayers::Through
    } else if back {
        PadLayers::Bottom
    } else {
        PadLayers::Top
    };

    let mut rot = angle;
    let (mut hole, mut slot) = (0.0, 0.0);
    match drill {
        Some(d) => {
            hole = d.dia;
            slot = d.slot;
        }
        None if kind == "thru_hole" => notes.add("drill", format!("thru_hole pad {number} has no drill")),
        None => {}
    }

    let mut custom = vec![];
    let shape = match shape_name {
        "rect" => PadShape::Rect,
        "circle" => PadShape::Round,
        "oval" => PadShape::Slot,
        "roundrect" => PadShape::Rect,
        "trapezoid" => {
            notes.add("shape", "trapezoid pad approximated by its rectangle");
            PadShape::Rect
        }
        "custom" => {
            custom = custom_outline(c, notes, &number);
            if !custom.is_empty() {
                size = bbox_size(&custom);
                PadShape::Rect
            } else if c.child("options").and_then(|o| o.value("anchor")) == Some("circle") {
                // No primitives: the anchor shape alone is the copper.
                PadShape::Round
            } else {
                PadShape::Rect
            }
        }
        other => {
            notes.add("shape", format!("unknown pad shape '{other}' drawn as a rectangle"));
            PadShape::Rect
        }
    };

    if let Some(d) = drill.filter(|d| d.vertical) {
        hole = d.dia;
        slot = d.slot;
        if custom.is_empty() {
            // Quarter turn: the slot now runs along the pad's x axis, and the copper box swaps its sides.
            rot += 90.0;
            size = [size[1], size[0]];
        } else {
            notes.add("drill", format!("vertical slot on custom pad {number} kept along its x axis"));
        }
    }

    if c.child("chamfer_ratio").is_some() || c.child("chamfer").is_some() {
        notes.add("shape", "chamfered pad corners dropped");
    }
    if c.child("clearance").is_some() {
        notes.add("clearance", "per-pad clearance override ignored");
    }
    if c.child("zone_connect").is_some() || c.child("thermal_bridge_width").is_some() || c.child("thermal_gap").is_some() {
        notes.add("thermal", "zone connection (thermal relief) settings ignored");
    }

    let mask = c
        .value_num("solder_mask_margin")
        .or_else(|| root.value_num("solder_mask_margin"))
        .unwrap_or(0.0);
    let p_abs = c.value_num("solder_paste_margin").or_else(|| root.value_num("solder_paste_margin"));
    let p_ratio = c.value_num("solder_paste_margin_ratio").or_else(|| root.value_num("solder_paste_margin_ratio"));
    let paste_expansion = match (p_abs, p_ratio) {
        (None, None) => None,
        (abs, ratio) => {
            let ratio = ratio.unwrap_or(0.0);
            if ratio != 0.0 {
                notes.add("paste", "solder_paste_margin_ratio folded into an absolute margin, using the smaller pad side");
            }
            Some(Nm::from_mm(abs.unwrap_or(0.0) + ratio * size[0].min(size[1])))
        }
    };

    PadItem::Copper(PadDef {
        number,
        pos: nm(pos),
        size: [Nm::from_mm(size[0]), Nm::from_mm(size[1])],
        shape,
        corner_radius: if shape_name == "roundrect" {
            Nm::from_mm(c.value_num("roundrect_rratio").unwrap_or(0.25).clamp(0.0, 0.5) * size[0].min(size[1]))
        } else {
            Nm::ZERO
        },
        hole: Nm::from_mm(hole),
        layers,
        rot_deg: rot as f32,
        paste,
        mask_expansion: Nm::from_mm(mask),
        paste_expansion,
        stack: None,
        custom: custom.into_iter().map(nm).collect(),
        slot: Nm::from_mm(slot),
        ..Default::default()
    })
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(n: Nm) -> f64 {
        n.mm64()
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-5
    }

    fn pad<'a>(d: &'a FootprintDef, n: &str) -> &'a PadDef {
        d.pads.iter().find(|p| p.number == n).unwrap_or_else(|| panic!("no pad {n}"))
    }

    const RESISTOR: &str = r#"(footprint "R_0603_1608Metric"
	(version 20260206)
	(generator "kicad-footprint-generator")
	(layer "F.Cu")
	(descr "Resistor SMD 0603")
	(tags "resistor")
	(property "Reference" "REF**" (at 0 -1.43 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
	(property "Value" "R_0603_1608Metric" (at 0 1.43 0) (layer "F.Fab") (effects (font (size 1 1) (thickness 0.15))))
	(property "KiLib_Generator" "SMD_2terminal" (at 0 0 0) (layer "F.SilkS") (hide yes) (effects (font (size 1 1))))
	(attr smd)
	(fp_line (start -0.237258 -0.5225) (end 0.237258 -0.5225) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
	(fp_line (start -0.237258 0.5225) (end 0.237258 0.5225) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
	(fp_rect (start -1.48 -0.73) (end 1.48 0.73) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
	(fp_rect (start -0.8 -0.4125) (end 0.8 0.4125) (stroke (width 0.1) (type solid)) (fill no) (layer "F.Fab"))
	(fp_text user "${REFERENCE}" (at 0 0 0) (layer "F.Fab") (effects (font (size 0.4 0.4) (thickness 0.06))))
	(pad "1" smd roundrect (at -0.825 0) (size 0.8 0.95) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25))
	(pad "2" smd roundrect (at 0.825 0) (size 0.8 0.95) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25))
	(model "${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.step"
		(offset (xyz 0 0 0))
		(scale (xyz 1 1 1))
		(rotate (xyz 0 0 90))
	)
)"#;

    #[test]
    fn resistor_0603_roundrect_pads_courtyard_and_model() {
        let imp = read(RESISTOR, "fallback").unwrap();
        let d = &imp.value;
        assert_eq!(d.name, "R_0603_1608Metric");
        assert_eq!(d.description, "Resistor SMD 0603");
        assert_eq!(d.prefix, "");
        assert!(d.show_designator);
        assert_eq!(d.pads.len(), 2);
        let p1 = pad(d, "1");
        assert!(close(mm(p1.pos[0]), -0.825) && close(mm(p1.pos[1]), 0.0));
        assert!(close(mm(p1.size[0]), 0.8) && close(mm(p1.size[1]), 0.95));
        assert_eq!(p1.shape, PadShape::Rect);
        assert!(close(mm(p1.corner_radius), 0.25 * 0.8));
        assert_eq!(p1.layers, PadLayers::Top);
        assert!(p1.paste, "F.Paste listed");
        assert_eq!(p1.hole, Nm(0));
        assert_eq!(p1.mask_expansion, Nm(0));
        assert_eq!(p1.paste_expansion, None);
        // Courtyard from F.CrtYd, not from the pads.
        assert!(close(mm(d.courtyard[0][0]), -1.48) && close(mm(d.courtyard[1][1]), 0.73));
        assert!(!d.courtyard_estimated, "a courtyard from F.CrtYd is not an estimate");
        // Two silkscreen lines, four fabrication sides (Mechanical 1); the user text is not kept.
        let silk = d
            .graphics
            .iter()
            .filter(|g| matches!(g, FpGraphic::Line { layer: Layer::TopOverlay, .. }))
            .count();
        let fab = d
            .graphics
            .iter()
            .filter(|g| matches!(g, FpGraphic::Line { layer: Layer::AssemblyTop, .. }))
            .count();
        assert_eq!((silk, fab, d.graphics.len()), (2, 4, 6));
        // The hidden KiLib property is not a designator; the model keeps its path and offsets as written.
        assert_eq!(d.models.len(), 1);
        assert!(d.models[0].path.ends_with("R_0603_1608Metric.step"));
        assert_eq!(d.models[0].rot_deg, [0.0, 0.0, 90.0]);
        assert_eq!(d.models[0].scale, 1.0);
        assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    }

    const SOIC8: &str = r#"(footprint "SOIC-8_3.9x4.9mm_P1.27mm"
	(layer "F.Cu")
	(descr "SOIC, 8 Pin")
	(property "Reference" "REF**" (at 0 -3.4 0) (layer "F.SilkS"))
	(attr smd)
	(fp_line (start -1.95 -2.45) (end 1.95 -2.45) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
	(fp_rect (start -3.7 -2.7) (end 3.7 2.7) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
	(pad "1" smd rect (at -2.475 -1.905) (size 1.95 0.6) (layers "F.Cu" "F.Paste" "F.Mask"))
	(pad "2" smd rect (at -2.475 -0.635) (size 1.95 0.6) (layers "F.Cu" "F.Paste" "F.Mask"))
	(pad "3" smd rect (at -2.475 0.635) (size 1.95 0.6) (layers "F.Cu" "F.Paste" "F.Mask"))
	(pad "4" smd rect (at -2.475 1.905) (size 1.95 0.6) (layers "F.Cu" "F.Paste" "F.Mask"))
	(pad "5" smd rect (at 2.475 1.905) (size 1.95 0.6) (layers "F.Cu" "F.Paste" "F.Mask"))
	(pad "6" smd rect (at 2.475 0.635) (size 1.95 0.6) (layers "F.Cu" "F.Paste" "F.Mask"))
	(pad "7" smd rect (at 2.475 -0.635) (size 1.95 0.6) (layers "F.Cu" "F.Paste" "F.Mask"))
	(pad "8" smd rect (at 2.475 -1.905) (size 1.95 0.6) (layers "F.Cu" "F.Paste" "F.Mask"))
)"#;

    #[test]
    fn soic8_smd_pads_in_order() {
        let imp = read(SOIC8, "x").unwrap();
        let d = &imp.value;
        assert_eq!(d.name, "SOIC-8_3.9x4.9mm_P1.27mm");
        assert_eq!(d.prefix, "");
        assert_eq!(d.pads.len(), 8);
        assert_eq!(
            d.pads.iter().map(|p| p.number.as_str()).collect::<Vec<_>>(),
            ["1", "2", "3", "4", "5", "6", "7", "8"]
        );
        assert!(d
            .pads
            .iter()
            .all(|p| p.shape == PadShape::Rect && p.layers == PadLayers::Top && p.paste && p.hole == Nm(0)));
        let p8 = pad(d, "8");
        assert!(close(mm(p8.pos[0]), 2.475) && close(mm(p8.pos[1]), -1.905));
        assert!(close(mm(d.courtyard[1][0]), 3.7));
        assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    }

    /// DIP-8 through hole: a round-cornered square pad, a vertical oval drill, a horizontal one, a
    /// non-plated mounting hole, a trapezoid pad and a pad with thermal relief settings.
    const DIP8: &str = r#"(footprint "DIP-8_W7.62mm"
	(descr "8-lead dip package")
	(attr through_hole)
	(fp_circle (center -0.5 -5.7) (end -0.3 -5.7) (stroke (width 0.2) (type solid)) (fill none) (layer "F.SilkS"))
	(fp_rect (start -5 -5.5) (end 5 5.5) (stroke (width 0.12) (type solid)) (fill none) (layer "F.CrtYd"))
	(pad "1" thru_hole rect (at -3.81 -3.81) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask"))
	(pad "2" thru_hole oval (at -3.81 -1.27) (size 1.6 2.4) (drill oval 0.8 1.4) (layers "*.Cu" "*.Mask"))
	(pad "3" thru_hole oval (at -3.81 1.27) (size 2.4 1.6) (drill oval 1.4 0.8) (layers "*.Cu" "*.Mask"))
	(pad "4" thru_hole trapezoid (at -3.81 3.81) (size 1.6 1.6) (rect_delta 0.2 0 ) (drill 0.8) (layers "*.Cu" "*.Mask") (zone_connect 2))
	(pad "" np_thru_hole circle (at 0 -4.5) (size 3.2 3.2) (drill 3.2) (layers "*.Cu" "*.Mask"))
)"#;

    #[test]
    fn dip8_through_hole_oval_drills_and_npth() {
        let imp = read(DIP8, "x").unwrap();
        let d = &imp.value;
        assert_eq!(d.description, "8-lead dip package");
        assert_eq!(d.pads.len(), 4);
        assert_eq!(d.npth.len(), 1);
        assert!(close(mm(d.npth[0].1), 3.2));
        assert!(close(mm(d.npth[0].0[1]), -4.5));

        let p1 = pad(d, "1");
        assert_eq!(p1.layers, PadLayers::Through);
        assert!(!p1.paste);
        assert_eq!(p1.shape, PadShape::Rect);
        assert!(close(mm(p1.hole), 0.8));
        assert_eq!(p1.slot, Nm(0));

        // Vertical oval drill (0.8 wide, 1.4 long): a quarter turn of the pad, copper sides swapped.
        let p2 = pad(d, "2");
        assert_eq!(p2.shape, PadShape::Slot);
        assert!(close(f64::from(p2.rot_deg), 90.0));
        assert!(close(mm(p2.hole), 0.8) && close(mm(p2.slot), 1.4));
        assert!(close(mm(p2.size[0]), 2.4) && close(mm(p2.size[1]), 1.6));

        // Horizontal oval drill (1.4 long along x): no rotation.
        let p3 = pad(d, "3");
        assert!(close(f64::from(p3.rot_deg), 0.0));
        assert!(close(mm(p3.hole), 0.8) && close(mm(p3.slot), 1.4));
        assert!(close(mm(p3.size[0]), 2.4));

        // The trapezoid and the thermal-relief pad are approximated/dropped, and each kind is reported once.
        let p4 = pad(d, "4");
        assert_eq!(p4.shape, PadShape::Rect);
        assert!(imp.warnings.iter().any(|w| w.starts_with("shape: trapezoid")), "{:?}", imp.warnings);
        assert!(imp.warnings.iter().any(|w| w.starts_with("thermal: ")), "{:?}", imp.warnings);
        assert_eq!(imp.warnings.len(), 2, "{:?}", imp.warnings);
    }

    /// A slotted connector: horizontal slot with a drill offset (warned), a vertical slot on a
    /// rectangular pad, and a pad whose mask/paste margins are given.
    const SLOTTED: &str = r#"(footprint "Slotted_Conn"
	(descr "Connector with slotted holes")
	(pad "1" thru_hole oval (at 0 0) (size 2.2 1.2) (drill oval 2.0 1.0 (offset 0.1 0)) (layers "*.Cu" "*.Mask")
		(solder_mask_margin 0.05)
	)
	(pad "2" smd rect (at 3 0 45) (size 1 0.5) (layers "F.Cu" "F.Paste" "F.Mask") (solder_mask_margin 0.03) (solder_paste_margin -0.02) (solder_paste_margin_ratio -0.1))
	(pad "3" thru_hole rect (at 6 0) (size 1.5 1.5) (drill oval 0.6 1.2) (layers "*.Cu" "*.Mask"))
)"#;

    #[test]
    fn slotted_connector_margins_and_offset_warning() {
        let imp = read(SLOTTED, "x").unwrap();
        let d = &imp.value;
        let p1 = pad(d, "1");
        assert!(close(mm(p1.hole), 1.0) && close(mm(p1.slot), 2.0));
        assert!(close(f64::from(p1.rot_deg), 0.0));
        assert!(close(mm(p1.mask_expansion), 0.05));
        assert!(imp.warnings.iter().any(|w| w.starts_with("drill: drill offset")), "{:?}", imp.warnings);

        let p2 = pad(d, "2");
        assert_eq!(p2.layers, PadLayers::Top);
        assert!(p2.paste);
        assert!(close(mm(p2.mask_expansion), 0.03));
        // Paste: absolute -0.02 plus ratio -0.1 of the smaller side (0.5 mm).
        assert!(close(mm(p2.paste_expansion.unwrap()), -0.07), "{:?}", p2.paste_expansion);
        assert!(imp.warnings.iter().any(|w| w.starts_with("paste: ")), "{:?}", imp.warnings);

        // Vertical slot 0.6 wide and 1.2 long: a quarter turn of the pad (the square copper is unchanged).
        let p3 = pad(d, "3");
        assert!(close(f64::from(p3.rot_deg), 90.0));
        assert!(close(mm(p3.hole), 0.6) && close(mm(p3.slot), 1.2));
    }

    /// Custom pad: one gr_poly kept as the outline; two primitives merged into their hull.
    const CUSTOM: &str = r#"(footprint "Custom_Pads"
	(fp_rect (start -2 -1) (end 2 1) (stroke (width 0.1) (type solid)) (fill no) (layer "F.CrtYd"))
	(pad "1" smd custom (at -1.5 0.5) (size 0.2 0.2) (layers "F.Cu" "F.Mask" "F.Paste")
		(options (clearance outline) (anchor rect))
		(primitives
			(gr_poly (pts (xy 0 0) (xy 2 0) (xy 2 1) (xy 1 2) (xy 0 1)) (width 0) (fill yes))
		)
	)
	(pad "2" smd custom (at 1.5 0 180) (size 0.2 0.2) (layers "F.Cu") (options (clearance outline) (anchor circle))
		(primitives
			(gr_rect (start -0.5 -0.5) (end 0.5 0.5) (width 0) (fill yes))
			(gr_circle (center 0 1) (end 0 1.5) (width 0) (fill yes))
			(gr_line (start 0 0) (end 1 1) (width 0.1))
		)
	)
)"#;

    #[test]
    fn custom_pad_outline_and_hull() {
        let imp = read(CUSTOM, "x").unwrap();
        let d = &imp.value;
        let p1 = pad(d, "1");
        assert_eq!(p1.custom.len(), 5, "single primitive kept as is");
        assert!(close(mm(p1.custom[3][0]), 1.0) && close(mm(p1.custom[3][1]), 2.0));
        assert!(close(mm(p1.pos[0]), -1.5) && close(mm(p1.size[0]), 2.0) && close(mm(p1.size[1]), 2.0));
        assert!(close(f64::from(p1.rot_deg), 0.0));

        let p2 = pad(d, "2");
        assert!(p2.custom.len() >= 4, "hull of the rectangle and the circle");
        // The hull reaches the circle's top (y = 1.5 mm, pad-relative).
        assert!(p2.custom.iter().any(|p| close(mm(p[1]), 1.5)));
        assert!(close(f64::from(p2.rot_deg), 180.0));
        assert!(
            imp.warnings.iter().any(|w| w.starts_with("outline: ") && w.contains("convex hull")),
            "{:?}",
            imp.warnings
        );
        assert!(imp.warnings.iter().any(|w| w.starts_with("custom: primitive 'gr_line'")), "{:?}", imp.warnings);
    }

    #[test]
    fn sheet_fields_of_a_board_footprint_are_silent() {
        let text = r#"(footprint "Lib:R" (layer "F.Cu") (uuid "u1") (at 1 1)
	(sheetname "Power")
	(sheetfile "power.kicad_sch")
	(pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu"))
)"#;
        let imp = read(text, "x").unwrap();
        assert!(
            !imp.warnings.iter().any(|w| w.contains("sheetname") || w.contains("sheetfile")),
            "{:?}",
            imp.warnings
        );
    }

    /// Net ties, arcs (three-point form), circles, polygons, board-edge and courtyard-less footprints.
    const GRAPHICS: &str = r#"(footprint "Graphics_Test"
	(pad "1" smd rect (at -0.5 0) (size 1 1) (layers "F.Cu"))
	(pad "2" smd rect (at 0.5 0) (size 1 1) (layers "F.Cu"))
	(pad "3" smd rect (at 2 0) (size 1 1) (layers "F.Cu"))
	(pad "4" smd rect (at 3 0) (size 1 1) (layers "F.Cu"))
	(net_tie_pad_groups "1,2" "3,4")
	(fp_arc (start 0 -1) (mid 0.707107 -0.707107) (end 1 0) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
	(fp_circle (center 0 0) (end 0.5 0) (stroke (width 0.12) (type solid)) (fill none) (layer "F.SilkS"))
	(fp_poly (pts (xy 0 0) (xy 1 0) (xy 0 1)) (stroke (width 0.1) (type solid)) (fill solid) (layer "B.SilkS"))
	(fp_line (start 0 0) (end 5 5) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))
)"#;

    #[test]
    fn net_ties_arcs_circles_and_polygons() {
        let imp = read(GRAPHICS, "x").unwrap();
        let d = &imp.value;
        assert_eq!(d.net_ties, vec![vec!["1".to_string(), "2".to_string()], vec!["3".to_string(), "4".to_string()]]);
        let arc = d.graphics.iter().find_map(|g| match g {
            FpGraphic::Arc {
                c,
                r,
                start_deg,
                end_deg,
                layer,
                ..
            } => Some((c, r, start_deg, end_deg, layer)),
            _ => None,
        });
        let (c, r, s, e, layer) = arc.expect("arc kept");
        assert_eq!(*layer, Layer::TopOverlay);
        assert!(close(mm(c[0]), 0.0) && close(mm(c[1]), 0.0));
        assert!(close(mm(*r), 1.0));
        // Angles are stored as f32: compare with f32-sized tolerance.
        assert!((f64::from(*s) - 270.0).abs() < 1e-3 && (f64::from(*e) - 360.0).abs() < 1e-3, "{s} {e}");
        let circle = d.graphics.iter().any(|g| matches!(g, FpGraphic::Circle { r, .. } if close(mm(*r), 0.5)));
        assert!(circle);
        // The polygon: three closed sides, on the back silkscreen.
        let poly = d
            .graphics
            .iter()
            .filter(|g| {
                matches!(
                    g,
                    FpGraphic::Line {
                        layer: Layer::BottomOverlay,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(poly, 3);
        assert!(imp.warnings.iter().any(|w| w.starts_with("edge: ")), "{:?}", imp.warnings);
        assert!(imp.warnings.iter().any(|w| w.starts_with("fill: ")), "{:?}", imp.warnings);
        // No courtyard: pads and kept graphics with a 0.25 mm margin. Pad 1 starts at x = -1.0, pad 4 ends
        // at x = 3.5; the edge line (not kept) does not count.
        assert!(imp.warnings.iter().any(|w| w.starts_with("courtyard: ")), "{:?}", imp.warnings);
        assert!(close(mm(d.courtyard[0][0]), -1.25), "{}", mm(d.courtyard[0][0]));
        assert!(close(mm(d.courtyard[1][0]), 3.75), "{}", mm(d.courtyard[1][0]));
    }

    #[test]
    fn non_plated_hole_pads_and_fallback_courtyard() {
        let src = r#"(footprint "Mount" (pad "" np_thru_hole circle (at 1 1) (size 2.5 2.5) (drill 2.5) (layers "*.Cu")))"#;
        let d = read(src, "x").unwrap();
        assert!(d.value.pads.is_empty());
        assert_eq!(d.value.npth.len(), 1);
        assert_eq!(d.value.name, "Mount");
        assert!(close(mm(d.value.npth[0].1), 2.5));
        // No courtyard in the file: the hole (centre 1, 1; diameter 2.5) plus a 0.25 mm margin.
        assert_eq!(d.warnings.len(), 1, "{:?}", d.warnings);
        assert!(d.warnings[0].starts_with("courtyard: "));
        assert!(close(mm(d.value.courtyard[0][0]), -0.5));
        assert!(close(mm(d.value.courtyard[1][0]), 2.5));
        assert!(d.value.courtyard_estimated, "an estimated courtyard is marked");
    }

    /// The KiCad 5 `module` form: bare numbers and names, old `fp_text` with a bare `hide` flag, and
    /// `(width ...)` directly on the line.
    const LEGACY: &str = r#"(module R_0805 (layer F.Cu) (tedit 5B1)
  (fp_text reference REF** (at 0 -1.5) (layer F.SilkS) hide
    (effects (font (size 1 1) (thickness 0.15))))
  (fp_text value R_0805 (at 0 1.5) (layer F.Fab)
    (effects (font (size 1 1) (thickness 0.15))))
  (fp_line (start -0.5 -0.5) (end 0.5 -0.5) (layer F.SilkS) (width 0.12))
  (pad 1 smd rect (at -0.9 0) (size 1 1.4) (layers F.Cu F.Paste F.Mask))
  (pad 2 smd rect (at 0.9 0) (size 1 1.4) (layers F.Cu F.Paste F.Mask))
)"#;

    #[test]
    fn legacy_module_form() {
        let d = read(LEGACY, "fallback").unwrap();
        let d = &d.value;
        assert_eq!(d.name, "R_0805");
        assert!(!d.show_designator, "bare hide flag on the reference");
        assert_eq!(d.pads.iter().map(|p| p.number.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        assert!(d.pads.iter().all(|p| p.paste && p.layers == PadLayers::Top));
        match &d.graphics[..] {
            [FpGraphic::Line {
                layer: Layer::TopOverlay,
                width,
                ..
            }] => assert!(close(mm(*width), 0.12)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn rejects_other_files_and_bad_syntax() {
        assert!(read("(kicad_symbol_lib (version 1))", "x").is_err());
        assert!(read("(footprint \"open", "x").is_err());
    }
}
