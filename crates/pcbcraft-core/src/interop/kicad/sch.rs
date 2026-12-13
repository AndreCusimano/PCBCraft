//! `.kicad_sch` schematics → `Sheet`. Clean-room: written from the public KiCad
//! file-format documentation.
//!
//! Units: KiCad schematics are in millimetres with Y down; PCBCraft sheets use 10-mil units with Y
//! down, so a position converts with `/ MM_PER_SCH_UNIT` and no flip.
//! Rotation: a positive KiCad angle turns counter-clockwise on screen, PCBCraft `rot` turns clockwise
//! in quarter turns, so `rot = -angle / 90 (mod 4)`.
//! Mirror: `PCBCraft::Part::mirror` is not used by the sheet geometry, so a mirrored instance gets its
//! own symbol definition (`"<lib id> (mirror x)"`) with the flip baked into its pins and drawing.
//! Symbol libraries: the `(lib_symbols ...)` section is handed to `kicad::sym::read_lib`; when that
//! fails (the reader is not ready) a pins-only fallback is used and a warning says so.

use crate::interop::kicad::{sym, MM_PER_SCH_UNIT};
use crate::interop::sexpr::{self, Sx};
use crate::interop::Imported;
use crate::model::*;
use crate::util::overbar::kicad_to_overbar;
use std::collections::BTreeMap;

/// A child sheet referenced by a hierarchical sheet symbol: its file name and the sheet name.
#[derive(Clone, Debug, PartialEq)]
pub struct SubSheet {
    pub file: String,
    pub name: String,
}

/// One schematic file: the sheet (symbols embedded from `lib_symbols`) and its child sheet files.
pub fn read(text: &str, name: &str) -> Result<Imported<(Sheet, Vec<SubSheet>)>, String> {
    let root = sexpr::parse(text).map_err(|e| format!("{name}: {e}"))?;
    if root.head() != Some("kicad_sch") {
        return Err(format!("{name}: not a KiCad schematic (kicad_sch expected)"));
    }
    let mut w: Vec<String> = vec![];
    let mut sheet = Sheet {
        title: name.to_string(),
        ..Sheet::default()
    };
    sheet.paper = paper_name(root.child("paper").and_then(|p| p.arg(0)).unwrap_or("A4"), &mut w);
    if let Some(tb) = root.child("title_block") {
        if let Some(t) = tb.value("title") {
            sheet.title = t.to_string();
        }
        if let Some(c) = tb.value("company") {
            sheet.params.insert("CompanyName".into(), c.into());
        }
        if let Some(r) = tb.value("rev") {
            sheet.params.insert("Revision".into(), r.into());
        }
        // The date and comments are read by the project import as project parameters (root sheet).
    }

    let lib = read_library(root.child("lib_symbols"), &mut w);
    let mut subs = vec![];
    for (idx, item) in root.args().iter().enumerate() {
        let Some(head) = item.head() else { continue };
        match head {
            "symbol" => place_symbol(item, idx, &lib, &mut sheet, &mut w),
            "wire" => match pts(item) {
                p if p.len() >= 2 => sheet.wires.push(Wire {
                    color: None,
                    locked: false,
                    width: Default::default(),
                    net_no: 0,
                    points: p,
                }),
                _ => w.push("wire with fewer than two points skipped".into()),
            },
            "bus" => match pts(item) {
                p if p.len() >= 2 => sheet.buses.push(Bus {
                    color: None,
                    locked: false,
                    width: Default::default(),
                    points: p,
                }),
                _ => w.push("bus with fewer than two points skipped".into()),
            },
            "bus_entry" => {
                let (Some(a), Some(d)) = (at_pt(item), item.child("size")) else {
                    w.push("bus_entry without position or size skipped".into());
                    continue;
                };
                let b = [a[0] + u(d.arg_num(0).unwrap_or(0.0)), a[1] + u(d.arg_num(1).unwrap_or(0.0))];
                sheet.bus_entries.push(BusEntry { locked: false, a, b });
            }
            "junction" => push_point(item, "junction", &mut w, |p| sheet.junctions.push(Junction::at(p))),
            "no_connect" => push_point(item, "no_connect", &mut w, |p| {
                sheet.no_ercs.push(NoErc {
                    color: None,
                    locked: false,
                    suppress: vec![],
                    pos: p,
                })
            }),
            "label" => {
                let text = kicad_to_overbar(item.arg(0).unwrap_or(""));
                push_point(item, "label", &mut w, |p| {
                    sheet.labels.push(NetLabel {
                        locked: false,
                        rot: 0,
                        pos: p,
                        text: text.clone(),
                        style: None,
                    })
                });
            }
            "global_label" | "hierarchical_label" => {
                let text = kicad_to_overbar(item.arg(0).unwrap_or(""));
                let io = io_of(item.child("shape").and_then(|s| s.arg(0)));
                let rot = rot_of(angle(item), head, &mut w);
                push_point(item, head, &mut w, |p| {
                    // Port width: PCBCraft's default port width (sheet_objects.rs).
                    sheet.ports.push(Port {
                        locked: false,
                        pos: p,
                        name: text.clone(),
                        io,
                        rot,
                        width: 40.0,
                        style: None,
                    })
                });
            }
            "text" => {
                let text = kicad_to_overbar(item.arg(0).unwrap_or(""));
                let size = font_units(item).unwrap_or(u(1.27));
                let rot = rot_of(angle(item), "text", &mut w);
                push_point(item, "text", &mut w, |p| {
                    sheet.texts.push(SchText {
                        locked: false,
                        pos: p,
                        text: text.clone(),
                        size,
                        rot,
                        style: None,
                    })
                });
            }
            "text_box" => {
                let (Some(p), Some(sz)) = (at_pt(item), xy_size(item)) else {
                    w.push("text_box without position or size skipped".into());
                    continue;
                };
                if angle(item) != 0.0 {
                    w.push("text_box rotation is not kept".into());
                }
                sheet.notes.push(SchNote {
                    locked: false,
                    collapsed: false,
                    fill: None,
                    border: None,
                    min: p,
                    max: [p[0] + sz[0], p[1] + sz[1]],
                    text: item.arg(0).unwrap_or("").to_string(),
                    style: None,
                });
            }
            "polyline" => {
                let p = pts(item);
                if p.len() < 2 {
                    w.push("polyline with fewer than two points skipped".into());
                } else if is_filled(item) {
                    sheet.drawings.push(SchDrawing::Polygon {
                        color: None,
                        ext: Default::default(),
                        width: 1.0,
                        points: p,
                        filled: true,
                    });
                } else {
                    sheet.drawings.push(SchDrawing::Line {
                        color: None,
                        ext: Default::default(),
                        points: p,
                        width: stroke_w(item),
                    });
                }
            }
            "rectangle" => match (xy_mm(item, "start"), xy_mm(item, "end")) {
                (Some(a), Some(b)) => sheet.drawings.push(SchDrawing::Rect {
                    color: None,
                    ext: Default::default(),
                    width: 1.0,
                    min: [a[0].min(b[0]), a[1].min(b[1])],
                    max: [a[0].max(b[0]), a[1].max(b[1])],
                    filled: is_filled(item),
                }),
                _ => w.push("rectangle without start/end skipped".into()),
            },
            "circle" => match (xy_mm(item, "center"), item.value_num("radius")) {
                (Some(c), Some(r)) => {
                    let r = u(r);
                    sheet.drawings.push(SchDrawing::Ellipse {
                        color: None,
                        ext: Default::default(),
                        width: 1.0,
                        c,
                        r: [r, r],
                        filled: is_filled(item),
                    })
                }
                _ => w.push("circle without center/radius skipped".into()),
            },
            "arc" => match (xy_mm(item, "start"), xy_mm(item, "mid"), xy_mm(item, "end")) {
                (Some(a), Some(m), Some(e)) => match arc_of(a, m, e) {
                    Some((c, r, start_deg, end_deg)) => sheet.drawings.push(SchDrawing::Arc {
                        color: None,
                        ext: Default::default(),
                        width: 1.0,
                        c,
                        r,
                        start_deg,
                        end_deg,
                    }),
                    None => w.push("arc through collinear points skipped".into()),
                },
                _ => w.push("arc without start/mid/end skipped".into()),
            },
            "sheet" => {
                let (sym_, sub) = sheet_symbol(item, &mut w);
                sheet.sheet_symbols.push(sym_);
                subs.push(sub);
            }
            "paper" | "title_block" | "lib_symbols" | "version" | "generator" | "generator_version" | "uuid" | "sheet_instances" | "symbol_instances"
            | "embedded_fonts" | "embedded_files" => {}
            "image" | "bitmap" | "rule_area" | "netclass_flag" | "group" | "bus_alias" | "table" => {
                w.push(format!("{head} is not supported and was skipped"));
            }
            other => w.push(format!("unknown token '{other}' ignored")),
        }
    }
    Ok(Imported {
        value: (sheet, subs),
        warnings: w,
    })
}

// ---------------------------------------------------------------- small helpers

/// mm → sheet units (10 mil).
fn u(mm: f64) -> f32 {
    (mm / MM_PER_SCH_UNIT) as f32
}

fn xy_mm(s: &Sx, head: &str) -> Option<[f32; 2]> {
    s.xy(head).map(|(x, y)| [u(x), u(y)])
}

fn at_pt(s: &Sx) -> Option<[f32; 2]> {
    xy_mm(s, "at")
}

fn xy_size(s: &Sx) -> Option<[f32; 2]> {
    let z = s.child("size")?;
    Some([u(z.arg_num(0)?), u(z.arg_num(1)?)])
}

/// Angle of `(at x y angle)` in degrees (0 when absent).
fn angle(s: &Sx) -> f64 {
    s.child("at").and_then(|a| a.arg_num(2)).unwrap_or(0.0)
}

/// Quarter turns of PCBCraft `rot` for a KiCad angle, and whether the angle was a multiple of 90.
fn quarter(deg: f64) -> (u8, bool) {
    let q = (deg / 90.0).round();
    let exact = (deg - q * 90.0).abs() < 1e-3;
    ((-(q as i64)).rem_euclid(4) as u8, exact)
}

fn rot_of(deg: f64, what: &str, w: &mut Vec<String>) -> u8 {
    let (r, exact) = quarter(deg);
    if !exact {
        w.push(format!("{what}: angle {deg} is not a multiple of 90 degrees, rounded"));
    }
    r
}

/// Points of a `(pts (xy x y) ...)` child, or of the `xy` children of `s` itself.
fn pts(s: &Sx) -> Vec<[f32; 2]> {
    s.child("pts")
        .unwrap_or(s)
        .children("xy")
        .filter_map(|p| Some([u(p.arg_num(0)?), u(p.arg_num(1)?)]))
        .collect()
}

fn stroke_w(s: &Sx) -> f32 {
    u(s.child("stroke").and_then(|st| st.value_num("width")).unwrap_or(0.0))
}

fn is_filled(s: &Sx) -> bool {
    s.child("fill").and_then(|f| f.value("type")).is_some_and(|t| t != "none")
}

fn font_units(s: &Sx) -> Option<f32> {
    s.child("effects")?.child("font")?.child("size")?.arg_num(0).map(u)
}

fn push_point(item: &Sx, what: &str, w: &mut Vec<String>, mut f: impl FnMut([f32; 2])) {
    match at_pt(item) {
        Some(p) => f(p),
        None => w.push(format!("{what} without position skipped")),
    }
}

fn io_of(shape: Option<&str>) -> PortIo {
    match shape {
        Some("input") => PortIo::Input,
        Some("output") => PortIo::Output,
        Some("bidirectional") => PortIo::Bidirectional,
        _ => PortIo::Unspecified,
    }
}

fn paper_name(p: &str, w: &mut Vec<String>) -> String {
    match p {
        "A4" | "A3" | "A2" => p.to_string(),
        "USLetter" | "Letter" => "Letter".into(),
        "USLedger" | "Ledger" | "Tabloid" => "Tabloid".into(),
        "A1" | "A0" => {
            w.push(format!("paper {p} is larger than PCBCraft sheets: A2 used"));
            "A2".into()
        }
        other => {
            w.push(format!("paper '{other}' is not a PCBCraft size: A4 used"));
            "A4".into()
        }
    }
}

/// Part uid from a KiCad uuid: FNV-1a 64-bit of the trimmed string, never 0 (same rule as the shared
/// `interop::kicad::uuid_hash` that the project importer uses; Opus dedupes at merge).
fn uuid_hash(uuid: &str) -> u64 {
    super::uuid_hash(uuid)
}

/// `(property "key" "value" ...)` of a symbol or sheet.
fn prop<'a>(s: &'a Sx, key: &str) -> Option<&'a str> {
    s.children("property").find(|p| p.arg(0) == Some(key)).and_then(|p| p.arg(1))
}

/// Designator from the `(instances (project (path "/..." (reference "R1"))))` of a placed symbol: the
/// path with the fewest segments (the root sheet's path in a single-sheet or root file).
fn instance_ref(s: &Sx) -> Option<String> {
    let mut best: Option<(String, usize)> = None;
    for project in s.child("instances")?.children("project") {
        for path in project.children("path") {
            let depth = path.arg(0)?.split('/').filter(|x| !x.is_empty()).count();
            let Some(r) = path.value("reference") else {
                continue;
            };
            if best.as_ref().is_none_or(|b| depth < b.1) {
                best = Some((r.to_string(), depth));
            }
        }
    }
    best.map(|b| b.0)
}

/// "R_1_1" → unit 1 (the style number is the last segment); None when the name has no unit part.
fn unit_of(name: &str) -> Option<u32> {
    let p: Vec<&str> = name.rsplit('_').collect();
    if p.len() < 3 {
        return None;
    }
    p[1].parse().ok()
}

fn pin_type(s: &str) -> PinType {
    match s {
        "input" => PinType::Input,
        "output" => PinType::Output,
        "bidirectional" => PinType::Bidirectional,
        "tri_state" => PinType::HiZ,
        "open_collector" => PinType::OpenCollector,
        "open_emitter" => PinType::OpenEmitter,
        "power_in" | "power_out" => PinType::Power,
        _ => PinType::Passive,
    }
}

/// Circle through three points: (centre, radius, start angle, end angle) in degrees, with the sweep
/// from start to end passing the middle point (angles in PCBCraft's sheet frame, Y down).
fn arc_of(a: [f32; 2], m: [f32; 2], e: [f32; 2]) -> Option<([f32; 2], f32, f32, f32)> {
    let (ax, ay) = (a[0] as f64, a[1] as f64);
    let (bx, by) = (m[0] as f64, m[1] as f64);
    let (cx, cy) = (e[0] as f64, e[1] as f64);
    let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    if d.abs() < 1e-9 {
        return None;
    }
    let (a2, b2, c2) = (ax * ax + ay * ay, bx * bx + by * by, cx * cx + cy * cy);
    let ux = (a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / d;
    let uy = (a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / d;
    let r = ((ax - ux).powi(2) + (ay - uy).powi(2)).sqrt();
    let ang = |x: f64, y: f64| (y - uy).atan2(x - ux).to_degrees();
    let norm = |v: f64| v.rem_euclid(360.0);
    let (s, mid, en) = (ang(ax, ay), ang(bx, by), ang(cx, cy));
    let d_end = norm(en - s);
    let d_mid = norm(mid - s);
    let end = if d_mid < d_end { s + d_end } else { s - (360.0 - d_end) };
    Some(([ux as f32, uy as f32], r as f32, s as f32, end as f32))
}

// ---------------------------------------------------------------- library symbols

/// The `(lib_symbols ...)` section as definitions keyed by lib id ("Device:R").
fn read_library(ls: Option<&Sx>, w: &mut Vec<String>) -> BTreeMap<String, SymbolDef> {
    let Some(ls) = ls else { return BTreeMap::new() };
    let entries: Vec<&Sx> = ls.children("symbol").collect();
    // The same `(symbol ...)` syntax as a library file: wrap the entries and let the symbol reader take them.
    let wrapper = Sx::list("kicad_symbol_lib", entries.iter().map(|e| (*e).clone()).collect());
    let read: Option<Vec<SymbolDef>> = match sym::read_lib(&sexpr::write(&wrapper)) {
        Ok(imp) => {
            w.extend(imp.warnings);
            Some(imp.value)
        }
        Err(e) => {
            w.push(format!("symbol reader unavailable ({e}): library drawings not read, pins only"));
            None
        }
    };
    let mut out = BTreeMap::new();
    for e in entries {
        let Some(id) = e.arg(0) else { continue };
        let found = read.as_ref().and_then(|defs| {
            defs.iter()
                .find(|d| d.name == id)
                .or_else(|| defs.iter().find(|d| id.rsplit(':').next() == Some(d.name.as_str())))
        });
        let mut def = match found {
            Some(d) => d.clone(),
            None => fallback_def(e),
        };
        def.name = id.to_string();
        apply_meta(&mut def, e);
        out.insert(id.to_string(), def);
    }
    out
}

/// Fills what the library entry says on top of the reader's definition: prefix, default value,
/// power style and the number of units.
fn apply_meta(def: &mut SymbolDef, e: &Sx) {
    if def.prefix.is_empty() {
        if let Some(r) = prop(e, "Reference") {
            def.prefix = r.trim_end_matches(|c: char| c == '?' || c.is_ascii_digit()).to_string();
        }
    }
    if def.default_value.is_empty() {
        if let Some(v) = prop(e, "Value") {
            def.default_value = v.to_string();
        }
    }
    if e.child("power").is_some() && def.power.is_none() {
        let short = def.name.rsplit(':').next().unwrap_or("").to_ascii_uppercase();
        def.power = Some(if short.contains("GND") { PowerStyle::Ground } else { PowerStyle::Power });
    }
    let units = e.children("symbol").filter_map(|s| unit_of(s.arg(0)?)).max().unwrap_or(0).max(1) as u8;
    def.parts = def.parts.max(units).max(1);
}

/// Pins-only definition of a library symbol, used while the symbol reader is unavailable. Pins
/// are in PCBCraft's frame: tip in sheet units, Y flipped from the library's Y-up, `dir` = direction
/// from the tip towards the body (0 +x, 1 +y, 2 -x, 3 -y).
fn fallback_def(e: &Sx) -> SymbolDef {
    let mut sources: Vec<(u32, &Sx)> = vec![(0, e)];
    for sub in e.children("symbol") {
        sources.push((unit_of(sub.arg(0).unwrap_or("")).unwrap_or(0), sub));
    }
    let mut pins = vec![];
    for (unit, src) in sources {
        for pin in src.children("pin") {
            let at = pin.child("at");
            let x = at.and_then(|a| a.arg_num(0)).unwrap_or(0.0);
            let y = at.and_then(|a| a.arg_num(1)).unwrap_or(0.0);
            let a = at.and_then(|a| a.arg_num(2)).unwrap_or(0.0);
            let dir = match (a.round() as i64).rem_euclid(360) {
                90 => 3,
                180 => 2,
                270 => 1,
                _ => 0,
            };
            pins.push(PinDef {
                number: pin.child("number").and_then(|n| n.arg(0)).unwrap_or("").to_string(),
                name: pin.child("name").and_then(|n| n.arg(0)).unwrap_or("").to_string(),
                ptype: pin_type(pin.arg(0).unwrap_or("")),
                pos: [u(x), u(-y)],
                len: u(pin.value_num("length").unwrap_or(0.0)),
                dir,
                show_number: true,
                show_name: true,
                part: unit as u8,
            });
        }
    }
    let parts = pins.iter().map(|p| p.part).max().unwrap_or(0).max(1);
    if parts <= 1 {
        // A single-unit symbol: every pin belongs to its one part.
        pins.iter_mut().for_each(|p| p.part = 0);
    }
    let dirs = [[1.0f32, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    let mut lo = [f32::MAX; 2];
    let mut hi = [f32::MIN; 2];
    for p in &pins {
        let d = dirs[p.dir as usize];
        for q in [p.pos, [p.pos[0] + d[0] * p.len, p.pos[1] + d[1] * p.len]] {
            lo = [lo[0].min(q[0]), lo[1].min(q[1])];
            hi = [hi[0].max(q[0]), hi[1].max(q[1])];
        }
    }
    let bbox = if pins.is_empty() { [[-10.0, -10.0], [10.0, 10.0]] } else { [lo, hi] };
    SymbolDef {
        name: String::new(),
        description: String::new(),
        prefix: String::new(),
        default_value: String::new(),
        power: None,
        parts,
        bbox,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flip {
    /// `(mirror x)`: y is negated (mirror about the X axis).
    NegY,
    /// `(mirror y)`: x is negated.
    NegX,
}

fn flip_pt(p: [f32; 2], f: Flip) -> [f32; 2] {
    match f {
        Flip::NegY => [p[0], -p[1]],
        Flip::NegX => [-p[0], p[1]],
    }
}

fn flip_angle(a: f32, f: Flip) -> f32 {
    match f {
        Flip::NegY => -a,
        Flip::NegX => 180.0 - a,
    }
}

fn flip_dir(d: u8, f: Flip) -> u8 {
    match (f, d) {
        (Flip::NegY, 1) => 3,
        (Flip::NegY, 3) => 1,
        (Flip::NegX, 0) => 2,
        (Flip::NegX, 2) => 0,
        (_, d) => d,
    }
}

fn flip_graphic(g: &SymGraphic, f: Flip) -> SymGraphic {
    let p = |q: &[f32; 2]| flip_pt(*q, f);
    match g {
        SymGraphic::Line { a, b, stroke, style } => SymGraphic::Line {
            a: p(a),
            b: p(b),
            stroke: *stroke,
            style: style.clone(),
        },
        SymGraphic::Polyline { pts, stroke, style } => SymGraphic::Polyline {
            pts: pts.iter().map(p).collect(),
            stroke: *stroke,
            style: style.clone(),
        },
        SymGraphic::Polygon { pts, filled, style } => SymGraphic::Polygon {
            pts: pts.iter().map(p).collect(),
            filled: *filled,
            style: style.clone(),
        },
        SymGraphic::Rect { min, max, filled, r, style } => {
            let (a, b) = (p(min), p(max));
            SymGraphic::Rect {
                min: [a[0].min(b[0]), a[1].min(b[1])],
                max: [a[0].max(b[0]), a[1].max(b[1])],
                filled: *filled,
                r: *r,
                style: style.clone(),
            }
        }
        SymGraphic::Ellipse { c, r, filled, style } => SymGraphic::Ellipse {
            c: p(c),
            r: *r,
            filled: *filled,
            style: style.clone(),
        },
        // Parametric angles flip as a circle's do (the radii stay on their axes).
        SymGraphic::EllArc {
            c,
            r,
            start_deg,
            end_deg,
            style,
        } => SymGraphic::EllArc {
            c: p(c),
            r: *r,
            start_deg: flip_angle(*end_deg, f),
            end_deg: flip_angle(*start_deg, f),
            style: style.clone(),
        },
        SymGraphic::Bezier { pts, style } => SymGraphic::Bezier {
            pts: pts.iter().map(p).collect(),
            style: style.clone(),
        },
        SymGraphic::Circle { c, r, filled, style } => SymGraphic::Circle {
            c: p(c),
            r: *r,
            filled: *filled,
            style: style.clone(),
        },
        // The sweep reverses under a flip, so start and end swap.
        SymGraphic::Arc {
            c,
            r,
            start_deg,
            end_deg,
            style,
        } => SymGraphic::Arc {
            c: p(c),
            r: *r,
            start_deg: flip_angle(*end_deg, f),
            end_deg: flip_angle(*start_deg, f),
            style: style.clone(),
        },
        SymGraphic::Text {
            pos,
            text,
            size,
            align,
            style,
            part,
            rot,
            upright,
        } => SymGraphic::Text {
            pos: p(pos),
            text: text.clone(),
            size: *size,
            align: *align,
            style: style.clone(),
            part: *part,
            rot: *rot,
            upright: *upright,
        },
    }
}

/// `def` flipped as the mirrored instance sees it (pins, directions, drawing, bounding box).
fn oriented(base: &SymbolDef, f: Flip) -> SymbolDef {
    let mut d = base.clone();
    for p in &mut d.pins {
        p.pos = flip_pt(p.pos, f);
        p.dir = flip_dir(p.dir, f);
    }
    d.graphics = base.graphics.iter().map(|g| flip_graphic(g, f)).collect();
    let (a, b) = (flip_pt(base.bbox[0], f), flip_pt(base.bbox[1], f));
    d.bbox = [[a[0].min(b[0]), a[1].min(b[1])], [a[0].max(b[0]), a[1].max(b[1])]];
    d
}

// ---------------------------------------------------------------- placed objects

fn place_symbol(item: &Sx, idx: usize, lib: &BTreeMap<String, SymbolDef>, sheet: &mut Sheet, w: &mut Vec<String>) {
    let Some(lib_id) = item.value("lib_id") else {
        w.push("symbol without lib_id skipped".into());
        return;
    };
    let Some(base) = lib.get(lib_id) else {
        w.push(format!("symbol {lib_id} is not in lib_symbols: skipped"));
        return;
    };
    let flip = match item.child("mirror").and_then(|m| m.arg(0)) {
        Some("x") => Some(Flip::NegY),
        Some("y") => Some(Flip::NegX),
        Some(other) => {
            w.push(format!("mirror '{other}' on {lib_id} is not recognised: not mirrored"));
            None
        }
        None => None,
    };
    let name = match flip {
        Some(f) => format!("{lib_id} (mirror {})", if f == Flip::NegY { "x" } else { "y" }),
        None => lib_id.to_string(),
    };
    if !sheet.symbols.contains_key(&name) {
        let def = match flip {
            Some(f) => oriented(base, f),
            None => base.clone(),
        };
        sheet.symbols.insert(name.clone(), def);
    }
    let Some(pos) = at_pt(item) else {
        w.push(format!("symbol {lib_id} without position placed at the origin"));
        return;
    };
    let mut rot = rot_of(angle(item), lib_id, w);
    // KiCad turns a symbol first and mirrors it after (on the sheet). The flip here is applied before the
    // turn, and a mirror followed by a turn r equals the turn -r followed by the mirror, so a mirrored
    // symbol takes the opposite quarter turn.
    if flip.is_some() {
        rot = (4 - rot) % 4;
    }
    let unit_no = item.child("unit").and_then(|u| u.arg_num(0)).unwrap_or(1.0).max(1.0) as u8;
    let def_parts = sheet.symbols.get(&name).map_or(1, |d| d.parts);
    let part = if def_parts > 1 { unit_no } else { 0 };

    let mut params: Vec<(String, String)> = vec![];
    for p in item.children("property") {
        let (Some(k), Some(v)) = (p.arg(0), p.arg(1)) else {
            continue;
        };
        if matches!(k, "Reference" | "Value" | "Description") || k.starts_with("ki_") || v.is_empty() {
            continue;
        }
        params.push((k.to_string(), v.to_string()));
    }
    let key = item.value("uuid").map(str::to_string).unwrap_or_else(|| format!("{lib_id}@{idx}"));
    sheet.parts.push(Part {
        uid: uuid_hash(&key),
        symbol: name,
        pos,
        rot,
        designator: instance_ref(item).or_else(|| prop(item, "Reference").map(str::to_string)).unwrap_or_default(),
        value: prop(item, "Value").unwrap_or("").to_string(),
        description: prop(item, "Description").unwrap_or("").to_string(),
        component: String::new(),
        mirror_x: false,
        mirror_y: false,
        part,
        params,
        ..Default::default()
    });
}

/// `(sheet ...)`: the sheet symbol with its entries (`(pin ...)`) and the child file it stands for.
fn sheet_symbol(item: &Sx, w: &mut Vec<String>) -> (SheetSymbol, SubSheet) {
    let name = prop(item, "Sheetname").unwrap_or("").to_string();
    let file = prop(item, "Sheetfile").unwrap_or("").to_string();
    let pos = at_pt(item).unwrap_or_else(|| {
        w.push(format!("sheet {name} without position at the origin"));
        [0.0, 0.0]
    });
    let size = xy_size(item).unwrap_or_else(|| {
        w.push(format!("sheet {name} without size: 10 x 10 units used"));
        [10.0, 10.0]
    });
    let [x0, y0] = pos;
    let [sw, sh] = size;
    let mut entries = vec![];
    for pin in item.children("pin") {
        let pname = pin.arg(0).unwrap_or("").to_string();
        let Some(at) = at_pt(pin) else {
            w.push(format!("sheet pin {pname} without position skipped"));
            continue;
        };
        // The side is the nearest edge of the box; the offset runs along it from the top-left corner.
        let dists = [
            (EntrySide::Left, (at[0] - x0).abs()),
            (EntrySide::Right, (at[0] - (x0 + sw)).abs()),
            (EntrySide::Top, (at[1] - y0).abs()),
            (EntrySide::Bottom, (at[1] - (y0 + sh)).abs()),
        ];
        let side = dists.iter().fold(dists[0], |best, d| if d.1 < best.1 { *d } else { best }).0;
        let offset = match side {
            EntrySide::Left | EntrySide::Right => at[1] - y0,
            EntrySide::Top | EntrySide::Bottom => at[0] - x0,
        };
        // Child ports are named through the same overbar conversion as labels (`BC_~{PG}` -> `BC_P\G\`).
        entries.push(SheetEntry {
            name: kicad_to_overbar(&pname),
            side,
            offset,
            io: io_of(pin.arg(1)),
            len: None,
        });
    }
    let sym_ = SheetSymbol {
        locked: false,
        pos,
        size,
        designator: name.clone(),
        child: file.clone(),
        entries,
        colours: Default::default(),
        link: Default::default(),
    };
    (sym_, SubSheet { file, name })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use crate::netlist::extract;

    /// Two vertical resistors (R1 at 200,200 and R2 at 300,200 in sheet units), a GND power symbol,
    /// wires with a junction, labels, a no-connect, a text, a text box, graphics and a sheet symbol.
    /// Pins of `Device:R`: 1 at (0, +3.81 mm up), 2 at (0, -3.81 mm down).
    const FIXTURE: &str = r##"(kicad_sch (version 20231120) (generator "eeschema") (generator_version "8.0")
  (uuid "11111111-0000-0000-0000-000000000001")
  (paper "A4")
  (title_block (title "Demo") (rev "B") (company "Acme") (date "2026-01-01"))
  (lib_symbols
    (symbol "Device:R" (pin_numbers hide) (pin_names (offset 0))
      (property "Reference" "R" (at 0 0 0))
      (property "Value" "R" (at 0 0 0))
      (symbol "R_0_1"
        (rectangle (start -1.016 2.54) (end 1.016 -2.54) (stroke (width 0.254) (type default)) (fill (type none))))
      (symbol "R_1_1"
        (pin passive line (at 0 3.81 270) (length 1.27)
          (name "~" (effects (font (size 1.27 1.27))))
          (number "1" (effects (font (size 1.27 1.27)))))
        (pin passive line (at 0 -3.81 90) (length 1.27)
          (name "~" (effects (font (size 1.27 1.27))))
          (number "2" (effects (font (size 1.27 1.27)))))))
    (symbol "power:GND" (power) (pin_names (offset 0))
      (property "Reference" "#PWR" (at 0 0 0))
      (property "Value" "GND" (at 0 0 0))
      (symbol "GND_0_1"
        (polyline (pts (xy 0 0) (xy 0 -1.27)) (stroke (width 0) (type default)) (fill (type none))))
      (symbol "GND_1_1"
        (pin power_in line (at 0 0 90) (length 0)
          (name "GND" (effects (font (size 1.27 1.27))))
          (number "1" (effects (font (size 1.27 1.27))))))))
  (junction (at 50.8 60.96) (diameter 0) (color 0 0 0 0) (uuid "j-1"))
  (no_connect (at 10.16 10.16) (uuid "nc-1"))
  (wire (pts (xy 50.8 54.61) (xy 50.8 60.96)) (stroke (width 0) (type default)) (uuid "w-1"))
  (wire (pts (xy 50.8 60.96) (xy 76.2 60.96) (xy 76.2 54.61)) (stroke (width 0) (type default)) (uuid "w-2"))
  (wire (pts (xy 50.8 46.99) (xy 50.8 43.18)) (stroke (width 0) (type default)) (uuid "w-3"))
  (wire (pts (xy 76.2 46.99) (xy 76.2 43.18)) (stroke (width 0) (type default)) (uuid "w-4"))
  (wire (pts (xy 101.6 45.72) (xy 96.52 45.72)) (stroke (width 0) (type default)) (uuid "w-5"))
  (label "NET_A" (at 63.5 60.96 0) (fields_autoplaced) (effects (font (size 1.27 1.27))) (uuid "l-1"))
  (label "VIN" (at 50.8 43.18 90) (effects (font (size 1.27 1.27))) (uuid "l-2"))
  (label "SIG" (at 96.52 45.72 0) (effects (font (size 1.27 1.27))) (uuid "l-3"))
  (text "Bench note" (exclude_from_sim no) (at 50.8 30.48 0) (effects (font (size 2.54 2.54))) (uuid "t-1"))
  (text_box "Note body" (exclude_from_sim no) (at 25.4 101.6 0) (size 50.8 12.7)
    (stroke (width 0) (type default)) (fill (type none)) (effects (font (size 1.27 1.27))) (uuid "tb-1"))
  (polyline (pts (xy 10 10) (xy 20 10)) (stroke (width 0.254) (type default)) (fill (type none)) (uuid "g-1"))
  (circle (center 30 30) (radius 2.54) (stroke (width 0.254) (type default)) (fill (type none)) (uuid "g-2"))
  (arc (start 40 30) (mid 42.54 32.54) (end 45.08 30) (stroke (width 0.254) (type default)) (uuid "g-3"))
  (symbol (lib_id "Device:R") (at 50.8 50.8 0) (unit 1)
    (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no)
    (uuid "aaaa-1")
    (property "Reference" "R1" (at 52 50 0))
    (property "Value" "10k" (at 52 52 0))
    (property "Footprint" "Resistor_SMD:R_0603_1608Metric" (at 50.8 50.8 0))
    (pin "1" (uuid "p-1a")) (pin "2" (uuid "p-1b"))
    (instances (project "Demo" (path "/11111111-0000-0000-0000-000000000001" (reference "R1") (unit 1)))))
  (symbol (lib_id "Device:R") (at 76.2 50.8 0) (unit 1)
    (uuid "aaaa-2")
    (property "Reference" "R2" (at 77 50 0))
    (property "Value" "4k7" (at 77 52 0))
    (property "Footprint" "" (at 76.2 50.8 0))
    (instances (project "Demo" (path "/11111111-0000-0000-0000-000000000001" (reference "R2") (unit 1)))))
  (symbol (lib_id "power:GND") (at 76.2 43.18 0) (unit 1)
    (uuid "aaaa-3")
    (property "Reference" "#PWR01" (at 76.2 43.18 0))
    (property "Value" "GND" (at 76.2 43.18 0))
    (instances (project "Demo" (path "/11111111-0000-0000-0000-000000000001" (reference "#PWR01") (unit 1)))))
  (symbol (lib_id "Device:R") (at 127 127 90) (unit 1) (mirror x)
    (uuid "aaaa-4")
    (property "Reference" "R3" (at 0 0 0))
    (property "Value" "1k" (at 0 0 0)))
  (sheet (at 101.6 40.64) (size 12.7 10.16) (fields_autoplaced)
    (stroke (width 0.1524) (type solid)) (fill (color 0 0 0 0.0000))
    (uuid "s-1")
    (property "Sheetname" "Power" (at 101.6 39.9 0))
    (property "Sheetfile" "power.kicad_sch" (at 101.6 51.4 0))
    (pin "SIG" input (at 101.6 45.72 180) (uuid "sp-1") (effects (font (size 1.27 1.27)))))
  (sheet_instances (path "/" (page "1")))
)"##;

    fn sheet_of(imp: &Imported<(Sheet, Vec<SubSheet>)>) -> &Sheet {
        &imp.value.0
    }

    fn part<'a>(s: &'a Sheet, des: &str) -> &'a Part {
        s.parts.iter().find(|p| p.designator == des).unwrap_or_else(|| panic!("no part {des}"))
    }

    fn near(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01
    }

    fn read_fixture() -> Imported<(Sheet, Vec<SubSheet>)> {
        read(FIXTURE, "demo.kicad_sch").expect("fixture reads")
    }

    #[test]
    fn counts_and_positions() {
        let imp = read_fixture();
        let s = sheet_of(&imp);
        assert_eq!(s.parts.len(), 4);
        assert_eq!(s.wires.len(), 5);
        assert_eq!(s.junctions.len(), 1);
        assert_eq!(s.no_ercs.len(), 1);
        assert_eq!(s.labels.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["NET_A", "VIN", "SIG"]);
        assert_eq!(s.texts.len(), 1);
        assert!((s.texts[0].size - 10.0).abs() < 0.01);
        assert_eq!(s.notes.len(), 1);
        assert!(near(s.notes[0].max, [300.0, 450.0]));
        assert_eq!(s.drawings.len(), 3, "polyline, circle and arc (library drawings are not sheet drawings)");
        assert_eq!(s.paper, "A4");
        assert_eq!(s.title, "Demo");
        assert_eq!(s.params.get("Revision").map(String::as_str), Some("B"));
        assert_eq!(s.params.get("CompanyName").map(String::as_str), Some("Acme"));
        assert!(near(s.junctions[0].pos, [200.0, 240.0]));
        assert!(near(s.wires[0].points[0], [200.0, 215.0]));
    }

    #[test]
    fn parts_carry_designator_value_footprint_and_position() {
        let imp = read_fixture();
        let s = sheet_of(&imp);
        let r1 = part(s, "R1");
        assert_eq!(r1.value, "10k");
        assert!(near(r1.pos, [200.0, 200.0]));
        assert_eq!(r1.rot, 0);
        assert_eq!(r1.symbol, "Device:R");
        assert!(r1.params.iter().any(|(k, v)| k == "Footprint" && v == "Resistor_SMD:R_0603_1608Metric"));
        assert_ne!(r1.uid, 0);
        assert_eq!(part(s, "R2").value, "4k7");
        assert!(near(part(s, "R2").pos, [300.0, 200.0]));
        let gnd = part(s, "#PWR01");
        assert_eq!(gnd.value, "GND");
        assert!(s.is_power(gnd));
        assert_eq!(s.symbols["power:GND"].power, Some(PowerStyle::Ground));
    }

    #[test]
    fn rotation_and_mirror_become_quarter_turns_and_flipped_definitions() {
        let imp = read_fixture();
        let s = sheet_of(&imp);
        let r3 = part(s, "R3");
        // KiCad 90 (counter-clockwise on screen) is quarter turn 3, but a mirrored symbol takes the opposite turn.
        assert_eq!(r3.rot, 1);
        assert_eq!(r3.symbol, "Device:R (mirror x)");
        let def = &s.symbols["Device:R (mirror x)"];
        // Pin 1 was at (0, -15) (top); mirror x negates y, so it moves to the bottom.
        let p1 = def.pins.iter().find(|p| p.number == "1").unwrap();
        assert!(near(p1.pos, [0.0, 15.0]));
        assert_eq!(p1.dir, 3);
    }

    #[test]
    fn sheet_symbol_and_sub_sheets() {
        let imp = read_fixture();
        let (s, subs) = &imp.value;
        assert_eq!(s.sheet_symbols.len(), 1);
        let sh = &s.sheet_symbols[0];
        assert!(near(sh.pos, [400.0, 160.0]));
        assert!(near(sh.size, [50.0, 40.0]));
        assert_eq!(sh.child, "power.kicad_sch");
        assert_eq!(sh.entries.len(), 1);
        assert_eq!(sh.entries[0].name, "SIG");
        assert_eq!(sh.entries[0].side, EntrySide::Left);
        assert!((sh.entries[0].offset - 20.0).abs() < 0.01);
        assert_eq!(
            subs,
            &vec![SubSheet {
                file: "power.kicad_sch".into(),
                name: "Power".into()
            }]
        );
    }

    #[test]
    fn arc_keeps_its_three_points() {
        let imp = read_fixture();
        let s = sheet_of(&imp);
        let SchDrawing::Arc { c, r, start_deg, end_deg, .. } = s.drawings.last().unwrap().clone() else {
            panic!("arc expected")
        };
        assert!((r - 10.0).abs() < 0.05, "radius {r}");
        // Start at 180 degrees, through the middle point at 90 (Y down), to 0: a decreasing sweep.
        assert!((start_deg - 180.0).abs() < 0.5 && end_deg.abs() < 0.5, "{start_deg} {end_deg}");
        assert!(c[0] > 160.0 && c[0] < 175.0);
    }

    #[test]
    fn netlist_names_follow_the_wires() {
        let imp = read_fixture();
        let sheet = imp.value.0.clone();
        let mut project = crate::model::Project::new("Demo".into());
        project.docs.push(crate::model::Document {
            id: 1,
            name: "Demo.SchDoc".into(),
            kind: crate::model::DocKind::Sheet(Box::new(sheet)),
        });
        let lib = Library::open(std::env::temp_dir().join("pcbcraft-kicadsch-tests-unused"), false);
        let nl = extract(&project, &lib);
        let pins = |name: &str| -> Vec<(String, String)> {
            let mut v: Vec<(String, String)> = nl
                .net(name)
                .unwrap_or_else(|| panic!("no net {name}"))
                .pins
                .iter()
                .map(|p| (p.designator.clone(), p.pin.clone()))
                .collect();
            v.sort();
            v
        };
        assert_eq!(pins("NET_A"), vec![("R1".into(), "2".into()), ("R2".into(), "2".into())]);
        assert_eq!(pins("VIN"), vec![("R1".into(), "1".into())]);
        // Power symbols are not listed as pins; the net is named by the power symbol's value.
        assert_eq!(pins("GND"), vec![("R2".into(), "1".into())]);
        assert!(nl.net("GND").unwrap().has_power_port);
    }

    /// A FET turned 90 degrees and mirrored (`(mirror x)`), with a wire and label at each of its
    /// source (pin 2, right) and drain (pin 3, left) pin. KiCad mirrors after it turns, so the source
    /// is on the right, as in a real board's netlist. Pin 1 (gate) is above the body.
    const MIRRORED_FET: &str = r##"(kicad_sch (version 20231120) (generator "eeschema") (generator_version "8.0")
  (uuid "22222222-0000-0000-0000-000000000002")
  (paper "A4")
  (lib_symbols
    (symbol "Device:Q" (pin_names (offset 0))
      (property "Reference" "Q" (at 0 0 0))
      (property "Value" "Q" (at 0 0 0))
      (symbol "Q_1_1"
        (pin passive line (at -5.08 0 0) (length 2.54)
          (name "G" (effects (font (size 1.27 1.27))))
          (number "1" (effects (font (size 1.27 1.27)))))
        (pin passive line (at 0 -5.08 90) (length 2.54)
          (name "S" (effects (font (size 1.27 1.27))))
          (number "2" (effects (font (size 1.27 1.27)))))
        (pin passive line (at 0 5.08 270) (length 2.54)
          (name "D" (effects (font (size 1.27 1.27))))
          (number "3" (effects (font (size 1.27 1.27))))))))
  (symbol (lib_id "Device:Q") (at 254 254 90) (mirror x) (unit 1)
    (property "Reference" "Q3" (at 0 0 0))
    (property "Value" "AO3400" (at 0 0 0))
    (uuid "q-3"))
  (wire (pts (xy 259.08 254) (xy 264.16 254)) (uuid "w-s"))
  (label "SRC" (at 264.16 254 0) (uuid "l-s"))
  (wire (pts (xy 248.92 254) (xy 243.84 254)) (uuid "w-d"))
  (label "DRN" (at 243.84 254 0) (uuid "l-d"))
  (sheet_instances (path "/" (page "1")))
)"##;

    #[test]
    fn mirrored_symbol_turned_a_quarter_puts_its_pins_where_kicad_does() {
        let imp = read(MIRRORED_FET, "fet.kicad_sch").expect("fet reads");
        let mut project = crate::model::Project::new("Demo".into());
        project.docs.push(crate::model::Document {
            id: 1,
            name: "FET.SchDoc".into(),
            kind: crate::model::DocKind::Sheet(Box::new(imp.value.0.clone())),
        });
        let lib = Library::open(std::env::temp_dir().join("pcbcraft-kicadsch-tests-unused"), false);
        let nl = extract(&project, &lib);
        let on = |net: &str| -> Vec<String> {
            nl.net(net)
                .unwrap_or_else(|| panic!("no net {net}"))
                .pins
                .iter()
                .map(|p| format!("{}.{}", p.designator, p.pin))
                .collect()
        };
        assert_eq!(on("SRC"), vec!["Q3.2".to_string()]);
        assert_eq!(on("DRN"), vec!["Q3.3".to_string()]);
    }

    #[test]
    fn sheet_pins_with_an_overbar_are_named_like_the_child_ports() {
        let text = r##"(kicad_sch (version 20231120) (generator "eeschema") (generator_version "8.0")
  (uuid "33333333-0000-0000-0000-000000000003")
  (paper "A4")
  (sheet (at 101.6 40.64) (size 12.7 10.16) (fields_autoplaced)
    (uuid "s-pg")
    (property "Sheetname" "PSU" (at 101.6 39.9 0))
    (property "Sheetfile" "PSU.kicad_sch" (at 101.6 51.4 0))
    (pin "BC_~{PG}" input (at 101.6 45.72 180) (uuid "sp-pg")))
  (sheet_instances (path "/" (page "1")))
)"##;
        let imp = read(text, "root.kicad_sch").expect("root reads");
        let entries = &imp.value.0.sheet_symbols[0].entries;
        // The child's hierarchical label `BC_~{PG}` is imported as the port `BC_P\G\`; the sheet pin must match it.
        assert_eq!(entries[0].name, "BC_P\\G\\");
    }

    #[test]
    fn rejects_other_files_and_reports_unknown_tokens() {
        assert!(read("(kicad_pcb (version 1))", "x.kicad_pcb").is_err());
        assert!(read("(kicad_sch (version 1)", "x.kicad_sch").is_err());
        let imp = read("(kicad_sch (version 1) (frobnicate 1) (paper \"User\" 300 200))", "x").unwrap();
        assert!(imp.warnings.iter().any(|m| m.contains("frobnicate")));
        assert!(imp.warnings.iter().any(|m| m.contains("paper")));
        assert_eq!(imp.value.0.paper, "A4");
    }

    #[test]
    fn quarter_turns_follow_kicad_counter_clockwise() {
        assert_eq!(quarter(0.0), (0, true));
        assert_eq!(quarter(90.0), (3, true));
        assert_eq!(quarter(180.0), (2, true));
        assert_eq!(quarter(270.0), (1, true));
        assert_eq!(quarter(-90.0), (1, true));
        assert!(!quarter(45.0).1);
    }

    #[test]
    fn uids_are_stable_trimmed_and_never_zero() {
        assert_eq!(uuid_hash("aaaa-1"), uuid_hash("aaaa-1"));
        assert_eq!(uuid_hash(" aaaa-1 "), uuid_hash("aaaa-1"));
        assert_ne!(uuid_hash("aaaa-1"), uuid_hash("aaaa-2"));
        assert_ne!(uuid_hash(""), 0);
    }
}
