//! `Sheet` → `.kicad_sch` text.
//!
//! Written from the public KiCad file-format description (schematic version 20231120, KiCad 8).
//! Decisions the task did not fix:
//! - Sheet units become mm with `MM_PER_SCH_UNIT`. Both formats have Y pointing down, so schematic
//!   positions are copied; library symbols are written with Y up, as the format requires.
//! - Rotation: PCBCraft `rot` turns clockwise on screen (`sheet::geom::rot_v`), KiCad angles turn
//!   counter-clockwise, so angle = (360 - 90 * rot) % 360.
//! - Mirror is not written: PCBCraft stores the flag but its geometry ignores it.
//! - Ground Port / Power Port parts become power symbols (`(power)` library symbols, the net name is
//!   the Value). Sheet Port parts and off-sheet connectors become global labels, `Sheet.ports`
//!   hierarchical labels and `Sheet.labels` local labels.
//! - Junctions: the explicit ones, plus one wherever three or more connections meet or a wire end
//!   lands on another wire (a T). A plain crossing gets none, as in PCBCraft.
//! - Ellipses become 48-gon polylines (schematics have no ellipse object); equal radii become circles.
//! - UUIDs are deterministic (FNV-1a and SplitMix64 over "<document>/<kind>/<id>") and shaped like
//!   version-4 UUIDs. Ids are the workspace uid when the object has one, else its index.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::interop::kicad::MM_PER_SCH_UNIT;
use crate::interop::sexpr::{self, Sx};
use crate::model::{builtin_symbol, EntrySide, Part, PinDef, PinType, PortIo, PowerStyle, SchDrawing, Sheet, SheetSymbol, SymGraphic, SymStroke, SymbolDef};
use crate::util::overbar::overbar_to_kicad;

const VERSION: &str = "20231120";
const GENERATOR: &str = "pcbcraft";
/// Library prefix of the symbols written to `lib_symbols` (`pcbcraft:Resistor`).
const LIB: &str = "pcbcraft";
/// Text size of labels, pins and fields, mm.
const FONT: f64 = 1.27;
/// Tolerance of the point-on-segment test, sheet units.
const EPS: f64 = 1e-3;
const S: f64 = MM_PER_SCH_UNIT;

type P = (f64, f64);
type Key = (i64, i64);

/// Writes one schematic. `title` is the document (project) name: it names the project in the
/// `instances` blocks and seeds the UUIDs. `children`: file names of the hierarchical sheets, in the
/// order of `sheet.sheet_symbols`; a missing name is derived from the child document name.
pub fn write(sheet: &Sheet, title: &str, children: &[String]) -> String {
    let mut doc = Doc {
        title: title.to_string(),
        root: String::new(),
    };
    doc.root = doc.id("root", "");

    let mut insts: Vec<Inst> = vec![];
    let mut defs: BTreeMap<String, SymbolDef> = BTreeMap::new();
    let mut global: Vec<Label> = vec![];
    let mut pin_points: Vec<[f32; 2]> = vec![];
    let mut power_n = 0u32;
    for (idx, part) in sheet.parts.iter().enumerate() {
        let Some(def) = resolve_def(sheet, &part.symbol) else {
            continue;
        };
        let tips: Vec<[f32; 2]> = def.pins.iter().map(|p| add(part.pos, rot_pt(p.pos, part.rot))).collect();
        pin_points.extend(tips.iter().copied());
        if def.power == Some(PowerStyle::Port) {
            global.push(Label {
                id: format!("part{idx}"),
                text: part.value.clone(),
                pos: tips.first().copied().unwrap_or(part.pos),
                rot: part.rot,
                shape: "passive",
            });
            continue;
        }
        let reference = if def.power.is_some() {
            power_n += 1;
            format!("#PWR{power_n:02}")
        } else if part.designator.is_empty() {
            format!("{}?", if def.prefix.is_empty() { "U" } else { def.prefix.as_str() })
        } else {
            part.designator.clone()
        };
        let key = if part.uid != 0 { format!("u{}", part.uid) } else { format!("i{idx}") };
        let unit = part.part.max(1).min(def.parts.max(1));
        defs.entry(def.name.clone()).or_insert_with(|| def.clone());
        insts.push(Inst {
            part,
            def,
            key,
            unit,
            reference,
        });
    }
    for (i, o) in sheet.off_sheets.iter().enumerate() {
        global.push(Label {
            id: format!("off{i}"),
            text: o.name.clone(),
            pos: o.pos,
            rot: o.rot,
            shape: "passive",
        });
    }
    let hier: Vec<Label> = sheet
        .ports
        .iter()
        .enumerate()
        .map(|(i, p)| Label {
            id: format!("port{i}"),
            text: p.name.clone(),
            pos: p.pos,
            rot: p.rot,
            shape: io_shape(p.io),
        })
        .collect();

    let mut top: Vec<Sx> = vec![
        Sx::list("version", vec![Sx::atom(VERSION)]),
        Sx::list("generator", vec![Sx::str(GENERATOR)]),
        Sx::list("uuid", vec![Sx::str(doc.root.clone())]),
        Sx::list("paper", vec![Sx::str(paper_name(&sheet.paper))]),
        title_block(sheet, title),
        Sx::list("lib_symbols", defs.values().map(lib_symbol).collect()),
    ];

    for (i, w) in sheet.wires.iter().enumerate() {
        for (j, seg) in w.points.windows(2).enumerate() {
            if seg[0] == seg[1] {
                continue;
            }
            top.push(Sx::list(
                "wire",
                vec![
                    Sx::list("pts", vec![xy(mm(seg[0])), xy(mm(seg[1]))]),
                    stroke(0.0),
                    doc.uid("wire", &format!("{i}/{j}")),
                ],
            ));
        }
    }
    for p in junction_points(sheet, &pin_points) {
        top.push(Sx::list(
            "junction",
            vec![
                at2(mm(p)),
                Sx::list("diameter", vec![num(0.0)]),
                Sx::list("color", vec![num(0.0), num(0.0), num(0.0), num(0.0)]),
                doc.uid("junction", &format!("{}/{}", p[0], p[1])),
            ],
        ));
    }
    for (i, n) in sheet.no_ercs.iter().enumerate() {
        top.push(Sx::list("no_connect", vec![at2(mm(n.pos)), doc.uid("noconn", &i.to_string())]));
    }
    for (i, b) in sheet.buses.iter().enumerate() {
        for (j, seg) in b.points.windows(2).enumerate() {
            if seg[0] == seg[1] {
                continue;
            }
            top.push(Sx::list(
                "bus",
                vec![
                    Sx::list("pts", vec![xy(mm(seg[0])), xy(mm(seg[1]))]),
                    stroke(0.0),
                    doc.uid("bus", &format!("{i}/{j}")),
                ],
            ));
        }
    }
    for (i, e) in sheet.bus_entries.iter().enumerate() {
        let (a, b) = (mm(e.a), mm(e.b));
        top.push(Sx::list(
            "bus_entry",
            vec![
                at2(a),
                Sx::list("size", vec![num(b.0 - a.0), num(b.1 - a.1)]),
                stroke(0.0),
                doc.uid("busentry", &i.to_string()),
            ],
        ));
    }
    for (i, l) in sheet.labels.iter().enumerate() {
        top.push(Sx::list(
            "label",
            vec![
                Sx::str(overbar_to_kicad(&l.text)),
                at3(mm(l.pos), 0),
                effects(FONT, &["left", "bottom"], false),
                doc.uid("label", &i.to_string()),
            ],
        ));
    }
    for l in &global {
        top.push(Sx::list(
            "global_label",
            vec![
                Sx::str(overbar_to_kicad(&l.text)),
                Sx::list("shape", vec![Sx::atom(l.shape)]),
                at3(mm(l.pos), angle_of_rot(l.rot)),
                effects(FONT, &["left"], false),
                doc.uid("global", &l.id),
                property("Intersheetrefs", "${INTERSHEET_REFS}", mm(l.pos), true),
            ],
        ));
    }
    for l in &hier {
        top.push(Sx::list(
            "hierarchical_label",
            vec![
                Sx::str(overbar_to_kicad(&l.text)),
                Sx::list("shape", vec![Sx::atom(l.shape)]),
                at3(mm(l.pos), angle_of_rot(l.rot)),
                effects(FONT, &["left"], false),
                doc.uid("hlabel", &l.id),
            ],
        ));
    }
    for inst in &insts {
        top.push(instance_sx(&doc, inst));
    }
    for (i, t) in sheet.texts.iter().enumerate() {
        top.push(Sx::list(
            "text",
            vec![
                Sx::str(overbar_to_kicad(&t.text)),
                Sx::list("exclude_from_sim", vec![Sx::atom("no")]),
                at3(mm(t.pos), angle_of_rot(t.rot)),
                effects(t.size as f64 * S, &[], false),
                doc.uid("text", &i.to_string()),
            ],
        ));
    }
    for (i, n) in sheet.notes.iter().enumerate() {
        let w = (n.max[0] - n.min[0]).abs() as f64 * S;
        let h = (n.max[1] - n.min[1]).abs() as f64 * S;
        top.push(Sx::list(
            "text_box",
            vec![
                Sx::str(n.text.as_str()),
                Sx::list("exclude_from_sim", vec![Sx::atom("no")]),
                at3(mm(n.min), 0),
                Sx::list("size", vec![num(w), num(h)]),
                Sx::list("margins", (0..4).map(|_| num(0.9525)).collect()),
                stroke(0.0),
                fill(false),
                effects(FONT, &["left", "top"], false),
                doc.uid("note", &i.to_string()),
            ],
        ));
    }
    for (i, d) in sheet.drawings.iter().enumerate() {
        top.push(drawing_sx(d, &doc, i));
    }
    for (k, ss) in sheet.sheet_symbols.iter().enumerate() {
        top.push(sheet_sx(&doc, k, ss, children));
    }
    top.push(Sx::list(
        "sheet_instances",
        vec![Sx::list("path", vec![Sx::str("/"), Sx::list("page", vec![Sx::str("1")])])],
    ));
    sexpr::write(&Sx::list("kicad_sch", top))
}

// ---------------------------------------------------------------- placed symbols

struct Inst<'a> {
    part: &'a Part,
    def: SymbolDef,
    key: String,
    unit: u8,
    reference: String,
}

/// A text label: local, global or hierarchical, anchored at `pos`, turned by `rot`.
struct Label {
    id: String,
    text: String,
    pos: [f32; 2],
    rot: u8,
    shape: &'static str,
}

fn resolve_def(sheet: &Sheet, name: &str) -> Option<SymbolDef> {
    sheet.symbols.get(name).cloned().or_else(|| builtin_symbol(name))
}

fn lib_id(name: &str) -> String {
    format!("{LIB}:{name}")
}

/// Unit of a pin. Pins without a unit belong to unit 1 of a single-unit symbol, and to the common
/// sub-symbol (unit 0) of a multi-unit one.
fn pin_unit(p: &PinDef, units: u8) -> u8 {
    if p.part == 0 {
        if units <= 1 {
            1
        } else {
            0
        }
    } else {
        p.part.min(units)
    }
}

fn pin_num(p: &PinDef) -> String {
    if p.number.is_empty() {
        "~".into()
    } else {
        p.number.clone()
    }
}

fn instance_sx(doc: &Doc, inst: &Inst) -> Sx {
    let part = inst.part;
    let def = &inst.def;
    let at = mm(part.pos);
    let power = def.power.is_some();
    let units = def.parts.max(1);
    let mut kids = vec![
        Sx::list("lib_id", vec![Sx::str(lib_id(&def.name))]),
        at3(at, angle_of_rot(part.rot)),
        Sx::list("unit", vec![num(inst.unit as f64)]),
        Sx::list("exclude_from_sim", vec![Sx::atom("no")]),
        Sx::list("in_bom", vec![yes_no(!power)]),
        Sx::list("on_board", vec![Sx::atom("yes")]),
        Sx::list("dnp", vec![Sx::atom("no")]),
        doc.uid("symbol", &inst.key),
        property("Reference", &inst.reference, (at.0, at.1 - 2.54), power),
        property("Value", &part.value, (at.0, at.1 + 2.54), false),
        property("Footprint", "", at, true),
        property("Datasheet", "~", at, true),
    ];
    for p in def.pins.iter() {
        let u = pin_unit(p, units);
        if u == 0 || u == inst.unit {
            kids.push(Sx::list(
                "pin",
                vec![Sx::str(pin_num(p)), doc.uid("pin", &format!("{}/{}", inst.key, pin_num(p)))],
            ));
        }
    }
    kids.push(Sx::list(
        "instances",
        vec![Sx::list(
            "project",
            vec![
                Sx::str(doc.title.as_str()),
                Sx::list(
                    "path",
                    vec![
                        Sx::str(format!("/{}", doc.root)),
                        Sx::list("reference", vec![Sx::str(inst.reference.as_str())]),
                        Sx::list("unit", vec![num(inst.unit as f64)]),
                    ],
                ),
            ],
        )],
    ));
    Sx::list("symbol", kids)
}

/// A library symbol: `pcbcraft:<name>`, with a sub-symbol for the common graphics and pins (`_0_1`)
/// and one per unit (`_<u>_1`). Y is flipped to the library's Y-up convention.
fn lib_symbol(def: &SymbolDef) -> Sx {
    let power = def.power.is_some();
    let units = def.parts.max(1);
    let mut kids = vec![];
    if power {
        kids.push(Sx::list("power", vec![]));
    }
    if !def.pins.iter().any(|p| p.show_number) {
        kids.push(Sx::list("pin_numbers", vec![Sx::atom("hide")]));
    }
    if !def.pins.iter().any(|p| p.show_name) {
        kids.push(Sx::list("pin_names", vec![Sx::list("offset", vec![num(0.0)]), Sx::atom("hide")]));
    }
    kids.push(Sx::list("exclude_from_sim", vec![Sx::atom("no")]));
    kids.push(Sx::list("in_bom", vec![yes_no(!power)]));
    kids.push(Sx::list("on_board", vec![Sx::atom("yes")]));
    let prefix = if power {
        "#PWR"
    } else if def.prefix.is_empty() {
        "U"
    } else {
        def.prefix.as_str()
    };
    let value = if def.default_value.is_empty() {
        def.name.as_str()
    } else {
        def.default_value.as_str()
    };
    kids.push(property("Reference", prefix, (0.0, 2.54), false));
    kids.push(property("Value", value, (0.0, -2.54), false));
    kids.push(property("Footprint", "", (0.0, 0.0), true));
    kids.push(property("Datasheet", "~", (0.0, 0.0), true));
    kids.push(property("Description", &def.description, (0.0, 0.0), true));

    let mut common: Vec<Sx> = def.graphics.iter().filter_map(|g| graphic_sx(g, &lib_mm)).collect();
    common.extend(def.pins.iter().filter(|p| pin_unit(p, units) == 0).map(|p| lib_pin(p, power)));
    if !common.is_empty() {
        kids.push(sub_symbol(&format!("{}_0_1", def.name), common));
    }
    for u in 1..=units {
        let pins: Vec<Sx> = def.pins.iter().filter(|p| pin_unit(p, units) == u).map(|p| lib_pin(p, power)).collect();
        if !pins.is_empty() {
            kids.push(sub_symbol(&format!("{}_{u}_1", def.name), pins));
        }
    }
    let mut head = vec![Sx::str(lib_id(&def.name))];
    head.extend(kids);
    Sx::list("symbol", head)
}

fn sub_symbol(name: &str, items: Vec<Sx>) -> Sx {
    let mut v = vec![Sx::str(name)];
    v.extend(items);
    Sx::list("symbol", v)
}

fn lib_pin(p: &PinDef, power: bool) -> Sx {
    let mut args = vec![
        Sx::atom(etype(p.ptype)),
        Sx::atom("line"),
        at3(lib_mm(p.pos), dir_angle(p.dir)),
        Sx::list("length", vec![num(p.len as f64 * S)]),
    ];
    if power {
        args.push(Sx::atom("hide"));
    }
    let kicad = overbar_to_kicad(&p.name);
    let name = if p.name.is_empty() { "~" } else { kicad.as_str() };
    args.push(Sx::list("name", vec![Sx::str(name), effects(FONT, &[], !p.show_name)]));
    args.push(Sx::list("number", vec![Sx::str(pin_num(p)), effects(FONT, &[], !p.show_number)]));
    Sx::list("pin", args)
}

/// A library graphic in library coordinates (`f` maps sheet units to mm). `None` for the `{value}`
/// text, which the Value property shows instead.
fn graphic_sx(g: &SymGraphic, f: &dyn Fn([f32; 2]) -> P) -> Option<Sx> {
    // The curves and a rectangle with round corners go out as polylines through their sampled outline.
    if let Some((pts, is_closed)) = g.curve_outline() {
        let filled = matches!(g, SymGraphic::Rect { filled: true, .. } | SymGraphic::Ellipse { filled: true, .. });
        let pts: Vec<P> = pts.iter().map(|&p| f(p)).collect();
        return Some(g_polyline(if is_closed { closed(pts) } else { pts }, 0.0, filled, None));
    }
    Some(match g {
        SymGraphic::Line { a, b, stroke, .. } => g_polyline(vec![f(*a), f(*b)], stroke_mm(*stroke), false, None),
        SymGraphic::Polyline { pts, stroke, .. } => g_polyline(pts.iter().map(|&p| f(p)).collect(), stroke_mm(*stroke), false, None),
        SymGraphic::Polygon { pts, filled, .. } => g_polyline(closed(pts.iter().map(|&p| f(p)).collect()), 0.0, *filled, None),
        SymGraphic::Rect { min, max, filled, .. } => g_rect(f(*min), f(*max), 0.0, *filled, None),
        // Written through `curve_outline` above.
        SymGraphic::Ellipse { .. } | SymGraphic::EllArc { .. } | SymGraphic::Bezier { .. } => return None,
        SymGraphic::Circle { c, r, filled, .. } => g_circle(f(*c), *r as f64 * S, 0.0, *filled, None),
        SymGraphic::Arc { c, r, start_deg, end_deg, .. } => {
            let (s, m, e) = arc_pts(*c, *r, *start_deg, *end_deg);
            g_arc(f(s), f(m), f(e), None)
        }
        SymGraphic::Text { pos, text, size, .. } => {
            let t = overbar_to_kicad(&text.replace("{value}", ""));
            let t = t.trim();
            if t.is_empty() {
                return None;
            }
            Sx::list("text", vec![Sx::str(t), at3(f(*pos), 0), effects(*size as f64 * S, &[], false)])
        }
    })
}

fn stroke_mm(s: SymStroke) -> f64 {
    match s {
        SymStroke::Line => 0.0,
        SymStroke::Thick14 => 0.2,
        SymStroke::Thick16 => 0.3,
    }
}

// ---------------------------------------------------------------- schematic drawings

fn drawing_sx(d: &SchDrawing, doc: &Doc, i: usize) -> Sx {
    let uid = Some(doc.uid("gfx", &i.to_string()));
    match d {
        SchDrawing::Line { points, width, .. } => g_polyline(points.iter().map(|&p| mm(p)).collect(), *width as f64 * S, false, uid),
        SchDrawing::Rect { min, max, filled, .. } => g_rect(mm(*min), mm(*max), 0.0, *filled, uid),
        SchDrawing::Polygon { points, filled, .. } => g_polyline(closed(points.iter().map(|&p| mm(p)).collect()), 0.0, *filled, uid),
        SchDrawing::Ellipse { c, r, filled, .. } => {
            if r[0] == r[1] {
                g_circle(mm(*c), r[0] as f64 * S, 0.0, *filled, uid)
            } else {
                g_polyline(closed(ellipse_pts(*c, *r)), 0.0, *filled, uid)
            }
        }
        SchDrawing::Arc { c, r, start_deg, end_deg, .. } => {
            let (s, m, e) = arc_pts(*c, *r, *start_deg, *end_deg);
            g_arc(mm(s), mm(m), mm(e), uid)
        }
        SchDrawing::Circle { c, r, filled, width, .. } => g_circle(mm(*c), *r as f64 * S, *width as f64 * S, *filled, uid),
        // Curves and rounded corners go out as polylines; a picture as its box (KiCad pictures are not written).
        SchDrawing::EllArc { width, .. } | SchDrawing::Bezier { width, .. } => g_polyline(
            d.new_kind_points().unwrap_or_default().into_iter().map(mm).collect(),
            *width as f64 * S,
            false,
            uid,
        ),
        SchDrawing::RoundRect { filled, width, .. } => g_polyline(
            closed(d.new_kind_points().unwrap_or_default().into_iter().map(mm).collect()),
            *width as f64 * S,
            *filled,
            uid,
        ),
        SchDrawing::Image { min, max, .. } => g_rect(mm(*min), mm(*max), 0.0, false, uid),
    }
}

fn g_polyline(pts: Vec<P>, width: f64, filled: bool, uid: Option<Sx>) -> Sx {
    let mut kids = vec![Sx::list("pts", pts.into_iter().map(xy).collect()), stroke(width), fill(filled)];
    kids.extend(uid);
    Sx::list("polyline", kids)
}

fn g_rect(a: P, b: P, width: f64, filled: bool, uid: Option<Sx>) -> Sx {
    let mut kids = vec![pair("start", a), pair("end", b), stroke(width), fill(filled)];
    kids.extend(uid);
    Sx::list("rectangle", kids)
}

fn g_circle(c: P, r: f64, width: f64, filled: bool, uid: Option<Sx>) -> Sx {
    let mut kids = vec![pair("center", c), Sx::list("radius", vec![num(r)]), stroke(width), fill(filled)];
    kids.extend(uid);
    Sx::list("circle", kids)
}

fn g_arc(s: P, m: P, e: P, uid: Option<Sx>) -> Sx {
    let mut kids = vec![pair("start", s), pair("mid", m), pair("end", e), stroke(0.0), fill(false)];
    kids.extend(uid);
    Sx::list("arc", kids)
}

/// Start, middle and end points of an arc (degrees, sheet coordinates).
fn arc_pts(c: [f32; 2], r: f32, a0: f32, a1: f32) -> ([f32; 2], [f32; 2], [f32; 2]) {
    let p = |a: f32| {
        let t = a.to_radians();
        [c[0] + r * t.cos(), c[1] + r * t.sin()]
    };
    (p(a0), p((a0 + a1) / 2.0), p(a1))
}

fn ellipse_pts(c: [f32; 2], r: [f32; 2]) -> Vec<P> {
    (0..48)
        .map(|i| {
            let t = i as f64 / 48.0 * std::f64::consts::TAU;
            mm([c[0] + r[0] * t.cos() as f32, c[1] + r[1] * t.sin() as f32])
        })
        .collect()
}

fn closed(mut pts: Vec<P>) -> Vec<P> {
    if let Some(&first) = pts.first() {
        pts.push(first);
    }
    pts
}

// ---------------------------------------------------------------- hierarchy

fn sheet_sx(doc: &Doc, k: usize, ss: &SheetSymbol, children: &[String]) -> Sx {
    let pos = mm(ss.pos);
    let (w, h) = (ss.size[0] as f64 * S, ss.size[1] as f64 * S);
    let stem = Path::new(&ss.child).file_stem().and_then(|s| s.to_str()).unwrap_or("sheet").to_string();
    let name = if ss.designator.is_empty() { stem.clone() } else { ss.designator.clone() };
    let file = children.get(k).cloned().unwrap_or_else(|| format!("{stem}.kicad_sch"));
    let sheet_uid = doc.id("sheet", &k.to_string());
    let mut kids = vec![
        at2(pos),
        Sx::list("size", vec![num(w), num(h)]),
        Sx::list("stroke", vec![Sx::list("width", vec![num(0.1524)]), Sx::list("type", vec![Sx::atom("solid")])]),
        Sx::list("fill", vec![Sx::list("color", vec![num(0.0), num(0.0), num(0.0), num(0.0)])]),
        Sx::list("uuid", vec![Sx::str(sheet_uid.as_str())]),
        property("Sheetname", &name, (pos.0, pos.1 - 0.635), false),
        property("Sheetfile", &file, (pos.0, pos.1 + h + 0.635), false),
    ];
    for (e_i, e) in ss.entries.iter().enumerate() {
        let p = mm(e.point(ss));
        kids.push(Sx::list(
            "pin",
            vec![
                Sx::str(e.name.as_str()),
                Sx::atom(io_shape(e.io)),
                at3(p, side_angle(e.side)),
                effects(FONT, &["left"], false),
                doc.uid("sheetpin", &format!("{k}/{e_i}")),
            ],
        ));
    }
    kids.push(Sx::list(
        "instances",
        vec![Sx::list(
            "project",
            vec![
                Sx::str(doc.title.as_str()),
                Sx::list(
                    "path",
                    vec![
                        Sx::str(format!("/{}/{}", doc.root, sheet_uid)),
                        Sx::list("page", vec![Sx::str((k + 2).to_string())]),
                    ],
                ),
            ],
        )],
    ));
    Sx::list("sheet", kids)
}

fn title_block(sheet: &Sheet, title: &str) -> Sx {
    let shown = |k: &str| sheet.params.get(k).map(String::as_str).filter(|v| !v.is_empty() && *v != "*");
    let doc_title = if sheet.title.is_empty() { title } else { sheet.title.as_str() };
    let mut kids = vec![Sx::list("title", vec![Sx::str(doc_title)])];
    if let Some(rev) = shown("Revision") {
        kids.push(Sx::list("rev", vec![Sx::str(rev)]));
    }
    if let Some(co) = shown("CompanyName") {
        kids.push(Sx::list("company", vec![Sx::str(co)]));
    }
    for (n, key) in ["DrawnBy", "CheckedBy", "ApprovedBy", "Engineer"].iter().enumerate() {
        if let Some(v) = shown(key) {
            kids.push(Sx::list("comment", vec![Sx::atom((n + 1).to_string()), Sx::str(v)]));
        }
    }
    Sx::list("title_block", kids)
}

/// KiCad's name for a paper size; anything it does not know is written as A4.
fn paper_name(p: &str) -> String {
    match p {
        "A0" | "A1" | "A2" | "A3" | "A4" | "A" | "B" | "C" | "D" | "E" => p.to_string(),
        "Letter" => "USLetter".into(),
        "Legal" => "USLegal".into(),
        "Ledger" | "Tabloid" => "USLedger".into(),
        _ => "A4".into(),
    }
}

fn io_shape(io: PortIo) -> &'static str {
    match io {
        PortIo::Unspecified => "passive",
        PortIo::Input => "input",
        PortIo::Output => "output",
        PortIo::Bidirectional => "bidirectional",
    }
}

fn side_angle(side: EntrySide) -> u32 {
    match side {
        EntrySide::Left => 180,
        EntrySide::Right => 0,
        EntrySide::Top => 90,
        EntrySide::Bottom => 270,
    }
}

// ---------------------------------------------------------------- junctions

/// Junctions to write: the explicit ones, plus every point where three or more connections meet
/// (wire ends, pin tips, wire interiors) and every wire end that lands on another wire.
fn junction_points(sheet: &Sheet, pins: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let segs: Vec<([f32; 2], [f32; 2])> = sheet
        .wires
        .iter()
        .flat_map(|w| w.points.windows(2).map(|s| (s[0], s[1])))
        .filter(|(a, b)| a != b)
        .collect();
    let explicit: BTreeSet<Key> = sheet.junctions.iter().map(|j| key(j.pos)).collect();
    let mut cands: BTreeMap<Key, [f32; 2]> = BTreeMap::new();
    for j in &sheet.junctions {
        cands.entry(key(j.pos)).or_insert(j.pos);
    }
    for (a, b) in &segs {
        cands.entry(key(*a)).or_insert(*a);
        cands.entry(key(*b)).or_insert(*b);
    }
    let mut out = vec![];
    for (k, p) in cands {
        let ends: usize = segs.iter().map(|(a, b)| (key(*a) == k) as usize + (key(*b) == k) as usize).sum();
        let pinc = pins.iter().filter(|q| key(**q) == k).count();
        let passes = segs.iter().filter(|(a, b)| on_interior(p, *a, *b)).count();
        if explicit.contains(&k) || ends + pinc + passes >= 3 || (ends >= 1 && passes >= 1) {
            out.push(p);
        }
    }
    out
}

fn key(p: [f32; 2]) -> Key {
    ((p[0] as f64 * 1000.0).round() as i64, (p[1] as f64 * 1000.0).round() as i64)
}

/// True when `p` lies strictly inside the segment `a`-`b`.
fn on_interior(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> bool {
    let (px, py) = (p[0] as f64, p[1] as f64);
    let (ax, ay) = (a[0] as f64, a[1] as f64);
    let (dx, dy) = (b[0] as f64 - ax, b[1] as f64 - ay);
    let len2 = dx * dx + dy * dy;
    let len = len2.sqrt();
    if len == 0.0 {
        return false;
    }
    let cross = dx * (py - ay) - dy * (px - ax);
    if cross.abs() > EPS * len {
        return false;
    }
    let dot = dx * (px - ax) + dy * (py - ay);
    dot > EPS * len && dot < len2 - EPS * len
}

// ---------------------------------------------------------------- geometry and units

/// Sheet units to mm (Y down).
fn mm(p: [f32; 2]) -> P {
    (p[0] as f64 * S, p[1] as f64 * S)
}

/// Sheet units to library mm (Y up).
fn lib_mm(p: [f32; 2]) -> P {
    (p[0] as f64 * S, -(p[1] as f64) * S)
}

fn add(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

/// Same rotation as `sheet::geom::rot_v`.
fn rot_pt(v: [f32; 2], r: u8) -> [f32; 2] {
    match r % 4 {
        0 => v,
        1 => [-v[1], v[0]],
        2 => [-v[0], -v[1]],
        _ => [v[1], -v[0]],
    }
}

/// KiCad angle (counter-clockwise, degrees) of a PCBCraft rotation (clockwise steps).
fn angle_of_rot(r: u8) -> u32 {
    (360 - 90 * (r as u32 % 4)) % 360
}

/// Angle of a pin in library coordinates: the direction from the tip towards the body.
fn dir_angle(dir: u8) -> u32 {
    [0, 270, 180, 90][(dir % 4) as usize]
}

fn etype(t: PinType) -> &'static str {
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

// ---------------------------------------------------------------- s-expression helpers

fn num(v: f64) -> Sx {
    Sx::num_atom(v)
}

fn yes_no(b: bool) -> Sx {
    Sx::atom(if b { "yes" } else { "no" })
}

fn xy(p: P) -> Sx {
    Sx::list("xy", vec![num(p.0), num(p.1)])
}

fn pair(name: &str, p: P) -> Sx {
    Sx::list(name, vec![num(p.0), num(p.1)])
}

fn at2(p: P) -> Sx {
    Sx::list("at", vec![num(p.0), num(p.1)])
}

fn at3(p: P, angle: u32) -> Sx {
    Sx::list("at", vec![num(p.0), num(p.1), num(angle as f64)])
}

fn stroke(width: f64) -> Sx {
    Sx::list("stroke", vec![Sx::list("width", vec![num(width)]), Sx::list("type", vec![Sx::atom("default")])])
}

fn fill(on: bool) -> Sx {
    Sx::list("fill", vec![Sx::list("type", vec![Sx::atom(if on { "outline" } else { "none" })])])
}

fn effects(size: f64, justify: &[&str], hide: bool) -> Sx {
    let mut kids = vec![Sx::list("font", vec![Sx::list("size", vec![num(size), num(size)])])];
    if !justify.is_empty() {
        kids.push(Sx::list("justify", justify.iter().map(|j| Sx::atom(*j)).collect()));
    }
    if hide {
        kids.push(Sx::atom("hide"));
    }
    Sx::list("effects", kids)
}

fn property(key: &str, value: &str, p: P, hide: bool) -> Sx {
    Sx::list("property", vec![Sx::str(key), Sx::str(value), at3(p, 0), effects(FONT, &[], hide)])
}

// ---------------------------------------------------------------- UUIDs

struct Doc {
    title: String,
    root: String,
}

impl Doc {
    fn id(&self, kind: &str, id: &str) -> String {
        uuid_of(&format!("{}\u{1f}{kind}\u{1f}{id}", self.title))
    }

    fn uid(&self, kind: &str, id: &str) -> Sx {
        Sx::list("uuid", vec![Sx::str(self.id(kind, id))])
    }
}

fn uuid_of(key: &str) -> String {
    let a = mix(fnv1a(key.as_bytes(), 0xcbf2_9ce4_8422_2325));
    let b = mix(fnv1a(key.as_bytes(), 0x6c62_272e_07bb_0142));
    let mut x = [0u8; 16];
    x[..8].copy_from_slice(&a.to_be_bytes());
    x[8..].copy_from_slice(&b.to_be_bytes());
    x[6] = (x[6] & 0x0f) | 0x40;
    x[8] = (x[8] & 0x3f) | 0x80;
    let h: String = x.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn fnv1a(bytes: &[u8], seed: u64) -> u64 {
    bytes.iter().fold(seed, |h, &b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_sheet, Bus, BusEntry, Junction, NetLabel, SheetEntry, Wire};

    fn near(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|v| (v - b).abs() < 1e-4)
    }

    fn at_of(x: &Sx) -> Option<(f64, f64)> {
        Some((x.child("at")?.arg_num(0)?, x.child("at")?.arg_num(1)?))
    }

    fn has_junction_at(root: &Sx, p: [f32; 2]) -> bool {
        let (x, y) = (p[0] as f64 * S, p[1] as f64 * S);
        root.children("junction")
            .any(|j| at_of(j).is_some_and(|(a, b)| (a - x).abs() < 1e-4 && (b - y).abs() < 1e-4))
    }

    fn segments(s: &Sheet) -> usize {
        s.wires.iter().map(|w| w.points.len().saturating_sub(1)).sum()
    }

    #[test]
    fn demo_sheet_round_trips_with_expected_counts() {
        let sheet = demo_sheet();
        let text = write(&sheet, "DemoBoard", &[]);
        let x = sexpr::parse(&text).expect("the writer output parses");
        assert_eq!(x.head(), Some("kicad_sch"));
        assert_eq!(x.value_num("version"), Some(20231120.0));
        assert_eq!(x.value("generator"), Some("pcbcraft"));
        assert_eq!(x.value("paper"), Some("A4"));
        assert_eq!(x.child("title_block").and_then(|t| t.value("title")), Some("DemoBoard"));
        assert_eq!(sexpr::parse(&sexpr::write(&x)).unwrap(), x, "write then parse keeps the tree");

        // Six distinct definitions: Resistor, Capacitor, Integrated Circuit, Diode, Power Port, Ground Port.
        let lib = x.child("lib_symbols").unwrap();
        assert_eq!(lib.children("symbol").count(), 6);
        assert!(lib
            .children("symbol")
            .any(|s| s.arg(0) == Some("pcbcraft:Ground Port") && s.items().iter().any(|i| i.head() == Some("power"))));

        // 14 parts: the Sheet Port is a global label, the other 13 are symbol instances.
        let insts: Vec<&Sx> = x.children("symbol").collect();
        assert_eq!(insts.len(), 13);
        let power = insts.iter().filter(|s| s.value("lib_id").is_some_and(|l| l.contains("Port"))).count();
        assert_eq!(power, 7, "3 Power Port and 4 Ground Port");
        assert_eq!(x.children("global_label").count(), 1);
        assert_eq!(x.children("label").count(), sheet.labels.len());
        assert_eq!(x.children("wire").count(), segments(&sheet));
        assert!(x.children("wire").all(|w| w.child("pts").is_some_and(|p| p.args().len() == 2)));
        let uuids = x
            .children("wire")
            .filter_map(|w| w.child("uuid")?.arg(0).map(str::to_string))
            .collect::<BTreeSet<_>>();
        assert_eq!(uuids.len(), segments(&sheet), "every wire has its own uuid");
    }

    #[test]
    fn symbol_angles_and_pins_follow_the_kicad_conventions() {
        let sheet = demo_sheet();
        let x = sexpr::parse(&write(&sheet, "DemoBoard", &[])).unwrap();
        // R1 is the first resistor: rot 1 (clockwise on screen) is angle 270.
        let r1 = x.children("symbol").find(|s| s.value("lib_id") == Some("pcbcraft:Resistor")).unwrap();
        assert_eq!(r1.child("at").unwrap().arg_num(2), Some(270.0));
        assert_eq!(r1.child("unit").unwrap().arg_num(0), Some(1.0));
        assert!(near(r1.child("at").unwrap().arg_num(0), 200.0 * S));

        // Library pins: pin 1 tip at -20 units (left), body to the right: angle 0; pin 2 mirrored.
        let lib = x.child("lib_symbols").unwrap();
        let res = lib.children("symbol").find(|s| s.arg(0) == Some("pcbcraft:Resistor")).unwrap();
        let unit = res.children("symbol").find(|s| s.arg(0) == Some("Resistor_1_1")).unwrap();
        let pins: Vec<&Sx> = unit.children("pin").collect();
        assert_eq!(pins.len(), 2);
        let (p1, p2) = (pins[0].child("at").unwrap(), pins[1].child("at").unwrap());
        assert!(near(p1.arg_num(0), -20.0 * S) && near(p1.arg_num(1), 0.0) && near(p1.arg_num(2), 0.0));
        assert!(near(p2.arg_num(0), 20.0 * S) && near(p2.arg_num(2), 180.0));
        assert_eq!(pins[0].arg(0), Some("passive"));
    }

    #[test]
    fn junctions_mark_t_joins_only() {
        let sheet = demo_sheet();
        let x = sexpr::parse(&write(&sheet, "DemoBoard", &[])).unwrap();
        // (200,290) lies on the vertical wire (200,270)-(200,320) and starts a horizontal wire: a T.
        assert!(has_junction_at(&x, [200.0, 290.0]));
        // Pin tips and wire ends that meet only pairwise are not junctions.
        assert!(!has_junction_at(&x, [200.0, 200.0]));
        assert!(!has_junction_at(&x, [200.0, 270.0]));
        assert!(!has_junction_at(&x, [200.0, 320.0]));

        // Crossing wires are not connected in PCBCraft: no junction for them.
        let cross = Sheet {
            wires: vec![
                Wire {
                    color: None,
                    locked: false,
                    width: Default::default(),
                    net_no: 0,
                    points: vec![[0.0, 10.0], [20.0, 10.0]],
                },
                Wire {
                    color: None,
                    locked: false,
                    width: Default::default(),
                    net_no: 0,
                    points: vec![[10.0, 0.0], [10.0, 20.0]],
                },
            ],
            ..Sheet::default()
        };
        let xc = sexpr::parse(&write(&cross, "Cross", &[])).unwrap();
        assert_eq!(xc.children("junction").count(), 0);
        // An explicit junction is always written, and a three-way corner gets one.
        let explicit = Sheet {
            wires: vec![
                Wire {
                    color: None,
                    locked: false,
                    width: Default::default(),
                    net_no: 0,
                    points: vec![[0.0, 0.0], [10.0, 0.0]],
                },
                Wire {
                    color: None,
                    locked: false,
                    width: Default::default(),
                    net_no: 0,
                    points: vec![[10.0, 0.0], [10.0, 10.0]],
                },
                Wire {
                    color: None,
                    locked: false,
                    width: Default::default(),
                    net_no: 0,
                    points: vec![[10.0, 0.0], [20.0, 0.0]],
                },
            ],
            junctions: vec![Junction::at([50.0, 50.0])],
            ..Sheet::default()
        };
        let xe = sexpr::parse(&write(&explicit, "Ex", &[])).unwrap();
        assert!(has_junction_at(&xe, [50.0, 50.0]));
        assert!(has_junction_at(&xe, [10.0, 0.0]));
        assert_eq!(xe.children("junction").count(), 2);
    }

    #[test]
    fn sheet_symbols_pins_and_child_files() {
        let mut s = Sheet::default();
        s.sheet_symbols = vec![SheetSymbol {
            locked: false,
            pos: [100.0, 100.0],
            size: [40.0, 30.0],
            designator: "Power".into(),
            child: "Power.SchDoc".into(),
            entries: vec![SheetEntry {
                name: "VIN".into(),
                side: EntrySide::Left,
                offset: 10.0,
                io: PortIo::Input,
                len: None,
            }],
            colours: Default::default(),
            link: Default::default(),
        }];
        s.ports = vec![crate::model::Port {
            locked: false,
            pos: [5.0, 5.0],
            name: "EN".into(),
            io: PortIo::Output,
            rot: 0,
            width: 40.0,
            style: None,
        }];
        s.labels = vec![NetLabel {
            locked: false,
            rot: 0,
            pos: [1.0, 1.0],
            text: "A".into(),
            style: None,
        }];
        s.buses = vec![Bus {
            color: None,
            locked: false,
            width: Default::default(),
            points: vec![[0.0, 40.0], [40.0, 40.0]],
        }];
        s.bus_entries = vec![BusEntry {
            locked: false,
            a: [10.0, 40.0],
            b: [20.0, 30.0],
        }];
        let text = write(&s, "Top", &["Power.kicad_sch".into()]);
        let x = sexpr::parse(&text).unwrap();
        let sheet = x.child("sheet").expect("one sheet symbol");
        let file = sheet.children("property").find(|p| p.arg(0) == Some("Sheetfile")).unwrap();
        assert_eq!(file.arg(1), Some("Power.kicad_sch"));
        let pin = sheet.child("pin").unwrap();
        assert_eq!((pin.arg(0), pin.arg(1)), (Some("VIN"), Some("input")));
        assert!(near(pin.child("at").unwrap().arg_num(2), 180.0));
        assert!(near(pin.child("at").unwrap().arg_num(0), 100.0 * S));
        assert!(near(pin.child("at").unwrap().arg_num(1), 110.0 * S));
        assert_eq!(x.children("hierarchical_label").count(), 1);
        assert_eq!(x.children("bus").count(), 1);
        assert_eq!(x.children("bus_entry").count(), 1);
        assert!(x.child("sheet_instances").is_some());
    }

    #[test]
    fn drawings_and_texts_are_written() {
        let mut s = Sheet::default();
        s.drawings = vec![
            SchDrawing::Line {
                color: None,
                ext: Default::default(),
                points: vec![[0.0, 0.0], [10.0, 0.0]],
                width: 1.0,
            },
            SchDrawing::Rect {
                color: None,
                ext: Default::default(),
                width: 1.0,
                min: [0.0, 0.0],
                max: [10.0, 10.0],
                filled: true,
            },
            SchDrawing::Polygon {
                color: None,
                ext: Default::default(),
                width: 1.0,
                points: vec![[0.0, 0.0], [10.0, 0.0], [0.0, 10.0]],
                filled: false,
            },
            SchDrawing::Ellipse {
                color: None,
                ext: Default::default(),
                width: 1.0,
                c: [0.0, 0.0],
                r: [5.0, 5.0],
                filled: false,
            },
            SchDrawing::Ellipse {
                color: None,
                ext: Default::default(),
                width: 1.0,
                c: [0.0, 0.0],
                r: [5.0, 3.0],
                filled: false,
            },
            SchDrawing::Arc {
                color: None,
                ext: Default::default(),
                width: 1.0,
                c: [0.0, 0.0],
                r: 5.0,
                start_deg: 0.0,
                end_deg: 90.0,
            },
        ];
        s.texts = vec![crate::model::SchText {
            locked: false,
            pos: [0.0, 0.0],
            text: "Hello".into(),
            size: 8.0,
            rot: 1,
            style: None,
        }];
        s.notes = vec![crate::model::SchNote {
            locked: false,
            collapsed: false,
            fill: None,
            border: None,
            min: [0.0, 0.0],
            max: [40.0, 20.0],
            text: "Note".into(),
            style: None,
        }];
        let x = sexpr::parse(&write(&s, "Draw", &[])).unwrap();
        assert_eq!(x.children("polyline").count(), 3);
        assert_eq!(x.children("rectangle").count(), 1);
        assert_eq!(x.children("circle").count(), 1);
        assert_eq!(x.children("arc").count(), 1);
        assert_eq!(x.children("text").count(), 1);
        assert_eq!(x.children("text_box").count(), 1);
        // Ellipse with unequal radii becomes a closed 48-gon (49 points with the repeated start).
        let ell = x.children("polyline").nth(2).unwrap();
        assert_eq!(ell.child("pts").unwrap().items().len() - 1, 49);
    }

    #[test]
    fn uuids_are_v4_shaped_and_stable() {
        let a = uuid_of("DemoBoard\u{1f}wire\u{1f}0/0");
        assert_eq!(a, uuid_of("DemoBoard\u{1f}wire\u{1f}0/0"));
        assert_ne!(a, uuid_of("DemoBoard\u{1f}wire\u{1f}0/1"));
        assert_eq!(a.len(), 36);
        let b = a.as_bytes();
        assert!(b[8] == b'-' && b[13] == b'-' && b[18] == b'-' && b[23] == b'-');
        assert_eq!(b[14], b'4');
        assert!(matches!(b[19], b'8' | b'9' | b'a' | b'b'));
        assert!(a.chars().all(|c| c == '-' || c.is_ascii_hexdigit()));
        // The same demo written twice is byte-identical.
        let s = demo_sheet();
        assert_eq!(write(&s, "DemoBoard", &[]), write(&s, "DemoBoard", &[]));
    }

    #[test]
    fn empty_sheet_has_no_symbols() {
        let x = sexpr::parse(&write(&Sheet::default(), "Empty", &[])).unwrap();
        assert_eq!(x.children("symbol").count(), 0);
        assert_eq!(x.child("lib_symbols").unwrap().items().len(), 1);
    }
}
