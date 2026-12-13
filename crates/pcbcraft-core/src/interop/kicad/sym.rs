//! `.kicad_sym` symbol libraries → `SymbolDef`s.
//!
//! Written from the public KiCad file-format description. Conventions used:
//! - a symbol's graphics and pins live in sub-symbols named `<name>_<unit>_<style>`; unit 0 and
//!   style 0 mean "common to all";
//! - the pin `at` angle is the direction from the pin tip towards the body, Y up;
//! - `(extends "parent")` derives a symbol: it takes the parent's drawing and overrides properties.
//!
//! Conversions: millimetres → 10-mil sheet units (`MM_PER_SCH_UNIT`), Y flipped to point down.
//! Things the sheet model cannot hold are approximated or dropped, each with a warning
//! `kind: detail (symbol)`, where `kind` is the word before the first colon.

use crate::interop::kicad::MM_PER_SCH_UNIT;
use crate::interop::sexpr::{self, Sx};
use crate::interop::Imported;
use crate::model::{PinDef, PinType, PowerStyle, SymGraphic, SymStroke, SymbolDef, TextAlign};
use crate::util::overbar::kicad_to_overbar;
use std::collections::{BTreeMap, HashMap, HashSet};

const MM: f64 = MM_PER_SCH_UNIT;

/// One symbol with the properties KiCad keeps beside it (footprint, datasheet, keywords): the
/// `SymbolDef` has no fields for them.
#[derive(Clone, Debug)]
pub struct SymEntry {
    pub def: SymbolDef,
    /// Every `(property "key" "value")` of the symbol, derived symbols with their parent's merged in.
    pub properties: BTreeMap<String, String>,
}

impl SymEntry {
    /// The Footprint property ("" when none): a footprint library name such as `Resistor_SMD:R_0603`.
    pub fn footprint(&self) -> &str {
        self.properties.get("Footprint").map_or("", String::as_str)
    }
}

/// Every symbol of a `.kicad_sym` file (derived symbols `extends` resolved; multi-unit symbols kept as
/// one def with its parts).
pub fn read_lib(text: &str) -> Result<Imported<Vec<SymbolDef>>, String> {
    let all = read_lib_entries(text)?;
    Ok(Imported {
        value: all.value.into_iter().map(|e| e.def).collect(),
        warnings: all.warnings,
    })
}

/// As `read_lib`, keeping each symbol's properties (footprint, datasheet, keywords).
pub fn read_lib_entries(text: &str) -> Result<Imported<Vec<SymEntry>>, String> {
    let root = sexpr::parse(text)?;
    if root.head() != Some("kicad_symbol_lib") {
        return Err("not a KiCad symbol library (no kicad_symbol_lib)".into());
    }
    let mut warnings = vec![];
    let mut by_name: HashMap<&str, &Sx> = HashMap::new();
    for node in root.children("symbol") {
        match node.arg(0) {
            Some(name) => {
                by_name.entry(name).or_insert(node);
            }
            None => warnings.push("symbol: entry without a name skipped".to_string()),
        }
    }
    let mut seen = HashSet::new();
    let mut out = vec![];
    for node in root.children("symbol") {
        let Some(name) = node.arg(0) else { continue };
        if !seen.insert(name) {
            warnings.push(format!("symbol: duplicate name {name} skipped"));
            continue;
        }
        match resolve(name, &by_name, 0, &mut warnings) {
            Ok(entry) => out.push(entry),
            Err(e) => warnings.push(format!("symbol: {name} skipped: {e}")),
        }
    }
    Ok(Imported { value: out, warnings })
}

/// Builds the entry of symbol `name`, following `extends` links (at most 8 levels).
fn resolve(name: &str, by_name: &HashMap<&str, &Sx>, depth: u8, w: &mut Vec<String>) -> Result<SymEntry, String> {
    let node = by_name.get(name).ok_or_else(|| format!("no symbol called {name}"))?;
    if depth > 8 {
        return Err("extends chain too deep".into());
    }
    let own_props = read_props(node);
    match node.value("extends") {
        None => {
            let def = parse_body(node, name, w);
            Ok(finish(name, own_props, def))
        }
        Some(parent) => {
            if node.children("symbol").next().is_some() {
                w.push(format!("extends: own sub-symbols ignored ({name})"));
            }
            let base = resolve(parent, by_name, depth + 1, w).map_err(|e| format!("parent {parent}: {e}"))?;
            let mut props = base.properties;
            props.extend(own_props);
            let mut def = base.def;
            // A derived power symbol keeps its own style when it declares one.
            if let Some(style) = power_style(node, name, &def.pins) {
                def.power = Some(style);
            }
            Ok(finish(name, props, def))
        }
    }
}

/// Fills in the name, description, prefix, value of a definition from its properties.
fn finish(name: &str, props: BTreeMap<String, String>, mut def: SymbolDef) -> SymEntry {
    def.name = name.into();
    def.description = props.get("Description").filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| name.into());
    let reference = props.get("Reference").map(|s| s.replace('?', "")).unwrap_or_default();
    // "#PWR" and similar are KiCad's internal designators: PCBCraft numbers nothing there.
    def.prefix = if def.power.is_some() || reference.starts_with('#') {
        String::new()
    } else {
        reference
    };
    def.default_value = props.get("Value").cloned().unwrap_or_default();
    SymEntry { def, properties: props }
}

fn read_props(node: &Sx) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for p in node.children("property") {
        if let (Some(k), Some(v)) = (p.arg(0), p.arg(1)) {
            m.insert(k.to_string(), v.to_string());
        }
    }
    m
}

/// True for `hide` written as a bare word (`hide`) or as `(hide yes)`.
fn is_hidden(x: &Sx) -> bool {
    x.has_flag("hide") || x.value("hide") == Some("yes")
}

struct Opts<'a> {
    name: &'a str,
    hide_numbers: bool,
    hide_names: bool,
}

#[derive(Default)]
struct Body {
    pins: Vec<PinDef>,
    graphics: Vec<SymGraphic>,
}

/// The definition of one symbol without its name and properties (see `finish`).
fn parse_body(node: &Sx, name: &str, w: &mut Vec<String>) -> SymbolDef {
    let opts = Opts {
        name,
        hide_numbers: node.child("pin_numbers").is_some_and(is_hidden),
        hide_names: node.child("pin_names").is_some_and(is_hidden),
    };
    let mut body = Body::default();
    // Items written directly in the symbol are common to all units and styles.
    collect(node, 0, &mut body, &opts, w);

    let prefix = format!("{name}_");
    let mut subs: Vec<(u8, u8, &Sx)> = vec![];
    let mut max_unit = 0u8;
    let mut style_skipped = false;
    for sub in node.children("symbol") {
        let sname = sub.arg(0).unwrap_or("");
        // In a schematic's lib_symbols the parent is "Lib:Name" while its units are "Name_u_s".
        let short = format!("{}_", name.rsplit_once(':').map(|(_, n)| n).unwrap_or(name));
        let Some(rest) = sname.strip_prefix(&prefix).or_else(|| sname.strip_prefix(&short)) else {
            w.push(format!("symbol: sub-symbol {sname} does not belong to {name}"));
            continue;
        };
        let parts: Vec<Option<u8>> = rest.split('_').map(|p| p.parse().ok()).collect();
        let (unit, style) = match parts.as_slice() {
            [Some(u), Some(s)] => (*u, *s),
            _ => {
                w.push(format!("symbol: unrecognised unit name {sname}"));
                continue;
            }
        };
        if style > 1 {
            // Style 2 is the De Morgan (alternate) body: the sheet editor draws one body.
            style_skipped = true;
            continue;
        }
        max_unit = max_unit.max(unit);
        subs.push((unit, style, sub));
    }
    subs.sort_by_key(|s| (s.0, s.1));
    for (unit, _, sub) in subs {
        collect(sub, unit, &mut body, &opts, w);
    }
    if style_skipped {
        w.push(format!("style: alternate (De Morgan) body not imported ({name})"));
    }
    let parts = max_unit.max(1);
    if parts > 1 {
        w.push(format!(
            "units: {parts} units drawn on one symbol ({name}); the sheet editor has no unit choice yet"
        ));
    }
    let power = power_style(node, name, &body.pins);
    let bbox = bbox_of(&body.graphics, &body.pins);
    SymbolDef {
        name: name.into(),
        description: String::new(),
        prefix: String::new(),
        default_value: String::new(),
        power,
        parts,
        bbox,
        pins: body.pins,
        graphics: body.graphics,
        part_offsets: vec![],
        alt0_name: String::new(),
        alternates: vec![],
        line_color: None,
        show_name_off: false,
        icon: Default::default(),
    }
}

/// Reads the pins and graphics written directly in `container`, all of unit `unit`.
fn collect(container: &Sx, unit: u8, body: &mut Body, o: &Opts, w: &mut Vec<String>) {
    for item in container.args() {
        let Some(head) = item.head() else { continue };
        match head {
            "pin" => match pin_of(item, unit, o, w) {
                Some(p) => body.pins.push(p),
                None => w.push(format!("pin: skipped without a position ({})", o.name)),
            },
            "rectangle" | "polyline" | "circle" | "arc" | "text" | "bezier" => {
                if let Some(g) = graphic_of(item, head, o, w) {
                    // Units often repeat the same outline: draw it once.
                    if !body.graphics.contains(&g) {
                        body.graphics.push(g);
                    }
                }
            }
            "text_box" | "image" | "rule_area" => w.push(format!("{head}: not imported ({})", o.name)),
            _ => {}
        }
    }
}

/// Power symbols: `(power)` / `(power global)` → a power object; `(power local)` → a port;
/// ground-like names (GND, Earth, VSS) → the ground style.
fn power_style(node: &Sx, name: &str, pins: &[PinDef]) -> Option<PowerStyle> {
    let flag = node.child("power")?;
    let up = name.to_ascii_uppercase();
    let ground = ["GND", "EARTH", "VSS"].iter().any(|k| up.contains(k)) || pins.iter().any(|p| p.name.to_ascii_uppercase().contains("GND"));
    Some(if ground {
        PowerStyle::Ground
    } else if flag.arg(0) == Some("local") {
        PowerStyle::Port
    } else {
        PowerStyle::Power
    })
}

/// mm (KiCad, Y up) → sheet units (Y down).
fn pt(x: f64, y: f64) -> [f32; 2] {
    [(x / MM) as f32, (-y / MM) as f32]
}

fn mm_to_units(v: f64) -> f32 {
    (v / MM) as f32
}

fn pts_of(item: &Sx) -> Vec<[f32; 2]> {
    let Some(list) = item.child("pts") else { return vec![] };
    list.children("xy").filter_map(|xy| Some(pt(xy.arg_num(0)?, xy.arg_num(1)?))).collect()
}

fn fill_of(item: &Sx) -> bool {
    item.child("fill").and_then(|f| f.value("type")).is_some_and(|t| t != "none")
}

/// Stroke width in mm → the three line weights of the sheet editor.
fn stroke_of(item: &Sx) -> SymStroke {
    let width = item.child("stroke").and_then(|s| s.value_num("width")).unwrap_or(0.0);
    if width < 0.2 {
        SymStroke::Line
    } else if width < 0.4 {
        SymStroke::Thick14
    } else {
        SymStroke::Thick16
    }
}

fn pin_type(s: &str) -> Option<PinType> {
    Some(match s {
        "input" => PinType::Input,
        "output" => PinType::Output,
        "bidirectional" => PinType::Bidirectional,
        "tri_state" => PinType::HiZ,
        // free, unspecified and no_connect have no sheet equivalent: passive is the closest.
        "passive" | "free" | "unspecified" | "no_connect" => PinType::Passive,
        "power_in" | "power_out" => PinType::Power,
        "open_collector" => PinType::OpenCollector,
        "open_emitter" => PinType::OpenEmitter,
        _ => return None,
    })
}

fn pin_of(p: &Sx, unit: u8, o: &Opts, w: &mut Vec<String>) -> Option<PinDef> {
    let at = p.child("at")?;
    let (x, y) = (at.arg_num(0)?, at.arg_num(1)?);
    let angle = at.arg_num(2).unwrap_or(0.0);
    let ptype = match pin_type(p.arg(0).unwrap_or("")) {
        Some(t) => t,
        None => {
            w.push(format!(
                "pin: unknown electrical type {} shown as passive ({})",
                p.arg(0).unwrap_or("?"),
                o.name
            ));
            PinType::Passive
        }
    };
    let hidden = is_hidden(p);
    // Direction from the tip to the body: the angle is in KiCad's Y-up frame, so the sheet's
    // Y-down vector is (cos, -sin).
    let th = angle.to_radians();
    let (dx, dy) = (th.cos(), -th.sin());
    let dir = if dx.abs() >= dy.abs() {
        if dx >= 0.0 {
            0
        } else {
            2
        }
    } else if dy >= 0.0 {
        1
    } else {
        3
    };
    let number = p.child("number").and_then(|c| c.arg(0)).unwrap_or("").to_string();
    let name = match p.child("name").and_then(|c| c.arg(0)) {
        Some("~") | None => String::new(),
        Some(n) => kicad_to_overbar(n),
    };
    // A hidden pin stays a connection point; without a drawn line it has length 0 (as the
    // built-in power objects do).
    let len = if hidden { 0.0 } else { mm_to_units(p.value_num("length").unwrap_or(0.0)) };
    Some(PinDef {
        number,
        name,
        ptype,
        pos: pt(x, y),
        len,
        dir,
        show_number: !hidden && !o.hide_numbers,
        show_name: !hidden && !o.hide_names,
        part: unit,
    })
}

fn graphic_of(item: &Sx, head: &str, o: &Opts, w: &mut Vec<String>) -> Option<SymGraphic> {
    let filled = fill_of(item);
    let stroke = stroke_of(item);
    match head {
        "rectangle" => {
            let a = pt(item.xy("start")?.0, item.xy("start")?.1);
            let b = pt(item.xy("end")?.0, item.xy("end")?.1);
            Some(SymGraphic::Rect {
                min: [a[0].min(b[0]), a[1].min(b[1])],
                max: [a[0].max(b[0]), a[1].max(b[1])],
                filled,
                r: 0.0,
                style: Default::default(),
            })
        }
        "polyline" => {
            let pts = pts_of(item);
            if pts.len() < 2 {
                return None;
            }
            Some(if filled {
                SymGraphic::Polygon {
                    pts,
                    filled: true,
                    style: Default::default(),
                }
            } else {
                SymGraphic::Polyline {
                    pts,
                    stroke,
                    style: Default::default(),
                }
            })
        }
        "circle" => {
            let (cx, cy) = item.xy("center")?;
            let r = item.value_num("radius")?;
            Some(SymGraphic::Circle {
                c: pt(cx, cy),
                r: mm_to_units(r),
                filled,
                style: Default::default(),
            })
        }
        "arc" => {
            let s = item.xy("start")?;
            let m = item.xy("mid")?;
            let e = item.xy("end")?;
            // Work in the sheet's frame, where the arc is drawn (Y down).
            let (s, m, e) = (pt(s.0, s.1), pt(m.0, m.1), pt(e.0, e.1));
            let s = [s[0] as f64, s[1] as f64];
            let m = [m[0] as f64, m[1] as f64];
            let e = [e[0] as f64, e[1] as f64];
            let Some((c, r)) = circle_through(s, m, e) else {
                w.push(format!("arc: collinear points, skipped ({})", o.name));
                return None;
            };
            let ang = |p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]).to_degrees().rem_euclid(360.0);
            let (a_s, a_m, a_e) = (ang(s), ang(m), ang(e));
            // The arc is drawn from start_deg increasing to end_deg: pick the direction that
            // passes through the mid point.
            let (start, end) = if (a_m - a_s).rem_euclid(360.0) < (a_e - a_s).rem_euclid(360.0) {
                (a_s, a_s + (a_e - a_s).rem_euclid(360.0))
            } else {
                (a_e, a_e + (a_s - a_e).rem_euclid(360.0))
            };
            Some(SymGraphic::Arc {
                c: [c[0] as f32, c[1] as f32],
                r: r as f32,
                start_deg: start as f32,
                end_deg: end as f32,
                style: Default::default(),
            })
        }
        "text" => {
            let text = kicad_to_overbar(item.arg(0)?);
            let at = item.child("at")?;
            let pos = pt(at.arg_num(0)?, at.arg_num(1)?);
            if at.arg_num(2).unwrap_or(0.0) != 0.0 {
                w.push(format!("text: rotation ignored ({})", o.name));
            }
            let effects = item.child("effects");
            let size = effects
                .and_then(|e| e.child("font"))
                .and_then(|f| f.child("size"))
                .and_then(|s| s.arg_num(0))
                .map_or(5.0, mm_to_units);
            let justify = effects.and_then(|e| e.child("justify"));
            let align = match justify {
                Some(j) if j.has_flag("left") || j.has_flag("right") => TextAlign::LeftCenter,
                Some(j) if j.has_flag("bottom") => TextAlign::CenterBottom,
                _ => TextAlign::CenterCenter,
            };
            Some(SymGraphic::Text {
                pos,
                text,
                size,
                align,
                style: None,
                part: 0,
                rot: 0,
                upright: false,
            })
        }
        "bezier" => {
            let p = pts_of(item);
            if p.len() != 4 {
                w.push(format!("bezier: needs four points, skipped ({})", o.name));
                return None;
            }
            w.push(format!("bezier: approximated by a polyline ({})", o.name));
            let mut out = Vec::with_capacity(17);
            for i in 0..=16 {
                let t = i as f64 / 16.0;
                let mt = 1.0 - t;
                let weights = [mt * mt * mt, 3.0 * mt * mt * t, 3.0 * mt * t * t, t * t * t];
                let mut q = [0f64; 2];
                for (weight, pk) in weights.iter().zip(p.iter()) {
                    q[0] += weight * pk[0] as f64;
                    q[1] += weight * pk[1] as f64;
                }
                out.push([q[0] as f32, q[1] as f32]);
            }
            Some(if filled {
                SymGraphic::Polygon {
                    pts: out,
                    filled: true,
                    style: Default::default(),
                }
            } else {
                SymGraphic::Polyline {
                    pts: out,
                    stroke,
                    style: Default::default(),
                }
            })
        }
        _ => None,
    }
}

/// Centre and radius of the circle through three points (None when they are collinear).
fn circle_through(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<([f64; 2], f64)> {
    let d = 2.0 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
    if d.abs() < 1e-12 {
        return None;
    }
    let a2 = a[0] * a[0] + a[1] * a[1];
    let b2 = b[0] * b[0] + b[1] * b[1];
    let c2 = c[0] * c[0] + c[1] * c[1];
    let ux = (a2 * (b[1] - c[1]) + b2 * (c[1] - a[1]) + c2 * (a[1] - b[1])) / d;
    let uy = (a2 * (c[0] - b[0]) + b2 * (a[0] - c[0]) + c2 * (b[0] - a[0])) / d;
    let r = ((a[0] - ux).powi(2) + (a[1] - uy).powi(2)).sqrt();
    Some(([ux, uy], r))
}

/// Box around the drawing and the pins (tips and bodies). A default box when there is nothing.
fn bbox_of(graphics: &[SymGraphic], pins: &[PinDef]) -> [[f32; 2]; 2] {
    let mut min = [f32::INFINITY; 2];
    let mut max = [f32::NEG_INFINITY; 2];
    let mut add = |p: [f32; 2]| {
        for k in 0..2 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    };
    for g in graphics {
        crate::model::graphic_points(g).into_iter().for_each(&mut add);
    }
    for p in pins {
        add(p.pos);
        let d = match p.dir {
            0 => [1.0, 0.0],
            1 => [0.0, 1.0],
            2 => [-1.0, 0.0],
            _ => [0.0, -1.0],
        };
        add([p.pos[0] + d[0] * p.len, p.pos[1] + d[1] * p.len]);
    }
    if min[0] > max[0] {
        return [[-1.0, -1.0], [1.0, 1.0]];
    }
    [min, max]
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESISTOR: &str = r#"(kicad_symbol_lib (version 20231120) (generator "test")
  (symbol "Res" (pin_numbers (hide yes)) (pin_names (offset 0)) (in_bom yes) (on_board yes)
    (property "Reference" "R?" (at 2 0 90) (effects (font (size 1.27 1.27))))
    (property "Value" "Res" (at 0 0 90) (effects (font (size 1.27 1.27))))
    (property "Footprint" "Resistor_SMD:R_0603_1608Metric" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
    (property "Description" "Resistor" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
    (symbol "Res_0_1"
      (rectangle (start -1.016 -2.54) (end 1.016 2.54) (stroke (width 0.254) (type default)) (fill (type none))))
    (symbol "Res_1_1"
      (pin passive line (at 0 3.81 270) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
      (pin passive line (at 0 -3.81 90) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27))))))))"#;

    /// Two units (a shared-looking amplifier and its second half, a De Morgan body to skip) plus a
    /// power unit with hidden pins.
    const OPAMP: &str = r#"(kicad_symbol_lib (version 20231120) (generator "test")
  (symbol "Amp_Dual" (pin_names (offset 0.254)) (in_bom yes) (on_board yes)
    (property "Reference" "U" (at 0 0 0) (effects (font (size 1.27 1.27))))
    (property "Value" "Amp_Dual" (at 0 0 0) (effects (font (size 1.27 1.27))))
    (property "Description" "Dual op-amp" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
    (symbol "Amp_Dual_1_1"
      (polyline (pts (xy -5 5) (xy 5 0) (xy -5 -5) (xy -5 5)) (stroke (width 0.254) (type default)) (fill (type background)))
      (pin input line (at -7.62 2.54 0) (length 2.54) (name "+" (effects (font (size 1.27 1.27)))) (number "3" (effects (font (size 1.27 1.27)))))
      (pin input line (at -7.62 -2.54 0) (length 2.54) (name "-" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27)))))
      (pin output line (at 7.62 0 180) (length 2.54) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27))))))
    (symbol "Amp_Dual_2_1"
      (polyline (pts (xy -5 5) (xy 5 0) (xy -5 -5) (xy -5 5)) (stroke (width 0.254) (type default)) (fill (type background)))
      (pin input line (at -7.62 2.54 0) (length 2.54) (name "+" (effects (font (size 1.27 1.27)))) (number "5" (effects (font (size 1.27 1.27)))))
      (pin input line (at -7.62 -2.54 0) (length 2.54) (name "-" (effects (font (size 1.27 1.27)))) (number "6" (effects (font (size 1.27 1.27)))))
      (pin output line (at 7.62 0 180) (length 2.54) (name "~" (effects (font (size 1.27 1.27)))) (number "7" (effects (font (size 1.27 1.27))))))
    (symbol "Amp_Dual_1_2"
      (polyline (pts (xy -5 -5) (xy 5 0) (xy -5 5)) (stroke (width 0.254) (type default)) (fill (type none))))
    (symbol "Amp_Dual_3_1"
      (pin power_in line (at 0 7.62 270) (length 2.54) hide (name "V+" (effects (font (size 1.27 1.27)))) (number "8" (effects (font (size 1.27 1.27)))))
      (pin power_in line (at 0 -7.62 90) (length 2.54) hide (name "V-" (effects (font (size 1.27 1.27)))) (number "4" (effects (font (size 1.27 1.27))))))))"#;

    const DERIVED: &str = r#"(kicad_symbol_lib (version 20231120) (generator "test")
  (symbol "Base" (in_bom yes)
    (property "Reference" "Q" (at 0 0 0) (effects (font (size 1.27 1.27))))
    (property "Value" "Base" (at 0 0 0) (effects (font (size 1.27 1.27))))
    (property "Footprint" "Pkg:SOT-23" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
    (symbol "Base_0_1"
      (circle (center 0 0) (radius 2.54) (stroke (width 0.254) (type default)) (fill (type none))))
    (symbol "Base_1_1"
      (pin passive line (at -5.08 0 0) (length 2.54) (name "B" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27))))) )
  )
  (symbol "Derived" (extends "Base")
    (property "Value" "Derived" (at 0 0 0) (effects (font (size 1.27 1.27))))
    (property "Description" "A derived part" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))))"#;

    const POWER: &str = r##"(kicad_symbol_lib (version 20231120) (generator "test")
  (symbol "GND" (power) (pin_numbers (hide yes)) (pin_names (offset 0) (hide yes)) (in_bom no)
    (property "Reference" "#PWR" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
    (property "Value" "GND" (at 0 -3.81 0) (effects (font (size 1.27 1.27))))
    (symbol "GND_0_1"
      (polyline (pts (xy 0 0) (xy 0 -1.27) (xy 1.27 -1.27) (xy 0 -2.54) (xy -1.27 -1.27) (xy 0 -1.27)) (stroke (width 0) (type default)) (fill (type none))))
    (symbol "GND_1_1"
      (pin power_in line (at 0 0 270) (length 0) hide (name "GND" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27))))))))"##;

    fn entry(text: &str, name: &str) -> SymbolDef {
        let all = read_lib(text).unwrap();
        all.value.into_iter().find(|d| d.name == name).unwrap()
    }

    #[test]
    fn resistor_pins_and_body() {
        let all = read_lib(RESISTOR).unwrap();
        assert!(all.warnings.is_empty(), "{:?}", all.warnings);
        let r = &all.value[0];
        assert_eq!(r.name, "Res");
        assert_eq!(r.prefix, "R");
        assert_eq!(r.default_value, "Res");
        assert_eq!(r.description, "Resistor");
        assert_eq!(r.parts, 1);
        assert_eq!(r.power, None);
        assert_eq!(r.pins.len(), 2);
        // Pin 1 sits at the top (KiCad y up) and points down into the body: sheet y is negative.
        let p1 = &r.pins[0];
        assert_eq!((p1.number.as_str(), p1.name.as_str()), ("1", ""));
        assert_eq!(p1.pos, [0.0, -15.0]);
        assert_eq!(p1.dir, 1);
        assert!((p1.len - 5.0).abs() < 1e-4);
        assert_eq!(p1.ptype, PinType::Passive);
        // pin_numbers hidden at symbol level: numbers are not drawn; names are (none here).
        assert!(!p1.show_number && p1.show_name);
        let p2 = &r.pins[1];
        assert_eq!(p2.pos, [0.0, 15.0]);
        assert_eq!(p2.dir, 3);
        assert_eq!(
            r.graphics,
            vec![SymGraphic::Rect {
                min: [-4.0, -10.0],
                max: [4.0, 10.0],
                filled: false,
                r: 0.0,
                style: Default::default()
            }]
        );
        assert_eq!(r.bbox, [[-4.0, -15.0], [4.0, 15.0]]);
        let e = read_lib_entries(RESISTOR).unwrap().value.remove(0);
        assert_eq!(e.footprint(), "Resistor_SMD:R_0603_1608Metric");
    }

    #[test]
    fn two_unit_opamp_with_power_unit() {
        let all = read_lib(OPAMP).unwrap();
        let d = all.value.iter().find(|d| d.name == "Amp_Dual").unwrap();
        assert_eq!(d.parts, 3);
        assert_eq!(d.prefix, "U");
        assert_eq!(d.description, "Dual op-amp");
        let parts: Vec<u8> = d.pins.iter().map(|p| p.part).collect();
        assert_eq!(parts, vec![1, 1, 1, 2, 2, 2, 3, 3]);
        // The two halves share one outline: drawn once, as a filled polygon.
        assert_eq!(d.graphics.iter().filter(|g| matches!(g, SymGraphic::Polygon { filled: true, .. })).count(), 1);
        assert!(!d.graphics.iter().any(|g| matches!(g, SymGraphic::Polyline { .. })));
        // The non-inverted pin of unit 1: input, pointing right into the body (dir 0 at left side).
        assert_eq!(d.pins[0].ptype, PinType::Input);
        assert_eq!(d.pins[0].dir, 0);
        assert_eq!(d.pins[2].ptype, PinType::Output);
        assert_eq!(d.pins[2].dir, 2);
        // Hidden power pins: connection point only, names and numbers not drawn.
        let v = &d.pins[6];
        assert_eq!(v.ptype, PinType::Power);
        assert_eq!(v.len, 0.0);
        assert!(!v.show_name && !v.show_number);
        assert!(all.warnings.iter().any(|w| w.starts_with("style: alternate (De Morgan)")));
        assert!(all.warnings.iter().any(|w| w.starts_with("units: 3 units")));
    }

    #[test]
    fn derived_symbol_takes_parent_drawing() {
        let all = read_lib(DERIVED).unwrap();
        let base = all.value.iter().find(|d| d.name == "Base").unwrap().clone();
        let der = all.value.iter().find(|d| d.name == "Derived").unwrap();
        assert_eq!(der.pins, base.pins);
        assert_eq!(der.graphics, base.graphics);
        assert_eq!(der.parts, base.parts);
        assert_eq!(der.default_value, "Derived");
        assert_eq!(der.description, "A derived part");
        assert_eq!(der.prefix, "Q");
        let e = read_lib_entries(DERIVED).unwrap();
        assert_eq!(e.value[1].footprint(), "Pkg:SOT-23");
    }

    #[test]
    fn power_symbols_get_their_style() {
        let g = entry(POWER, "GND");
        assert_eq!(g.power, Some(PowerStyle::Ground));
        assert_eq!(g.prefix, "");
        assert_eq!(g.pins[0].ptype, PinType::Power);
        assert_eq!(g.pins[0].len, 0.0);
        let vcc = entry(
            r#"(kicad_symbol_lib (symbol "VCC" (power global) (pin power_in line (at 0 0 90) (length 0) hide (name "VCC" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))))"#,
            "VCC",
        );
        assert_eq!(vcc.power, Some(PowerStyle::Power));
        let flag = entry(
            r#"(kicad_symbol_lib (symbol "PORT" (power local) (pin power_in line (at 0 0 90) (length 0) (name "P" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))))"#,
            "PORT",
        );
        assert_eq!(flag.power, Some(PowerStyle::Port));
    }

    #[test]
    fn arc_runs_through_its_mid_point() {
        let text = r#"(kicad_symbol_lib (symbol "A" (symbol "A_0_1"
            (arc (start 1 0) (mid 0 1) (end -1 0) (stroke (width 0) (type default)) (fill (type none))))))"#;
        let a = entry(text, "A");
        match &a.graphics[0] {
            SymGraphic::Arc { c, r, start_deg, end_deg, .. } => {
                assert!(c[0].abs() < 1e-4 && c[1].abs() < 1e-4);
                assert!((r - 1.0 / MM as f32).abs() < 1e-3);
                // Mid point (KiCad y=1 → sheet y=-1/0.254) is at 270 degrees, between 180 and 360.
                assert!((start_deg - 180.0).abs() < 1e-3 && (end_deg - 360.0).abs() < 1e-3, "{start_deg} {end_deg}");
            }
            other => panic!("expected an arc, got {other:?}"),
        }
    }

    #[test]
    fn bezier_is_a_polyline_with_a_warning() {
        let text = r#"(kicad_symbol_lib (symbol "B" (symbol "B_0_1"
            (bezier (pts (xy 0 0) (xy 1 2) (xy 2 2) (xy 3 0)) (stroke (width 0) (type default)) (fill (type none))))))"#;
        let all = read_lib(text).unwrap();
        match &all.value[0].graphics[0] {
            SymGraphic::Polyline { pts, .. } => {
                assert_eq!(pts.len(), 17);
                assert_eq!(pts[0], [0.0, 0.0]);
            }
            other => panic!("expected a polyline, got {other:?}"),
        }
        assert!(all.warnings.iter().any(|w| w.starts_with("bezier: approximated")));
    }

    #[test]
    fn hidden_pin_names_and_numbers() {
        let text = r#"(kicad_symbol_lib (symbol "H" (pin_names (hide yes)) (pin_numbers (hide yes)) (symbol "H_1_1"
            (pin input line (at -5.08 0 0) (length 2.54) (name "IN" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27))))))))"#;
        let p = &entry(text, "H").pins[0];
        assert!(!p.show_name && !p.show_number);
        assert_eq!(p.dir, 0);
        assert!((p.len - 10.0).abs() < 1e-4);
        assert_eq!(p.name, "IN");
    }

    #[test]
    fn unknown_units_and_bad_files() {
        assert!(read_lib("(kicad_footprint (version 1))").is_err());
        assert!(read_lib("(kicad_symbol_lib (symbol \"x\"").is_err());
        let all = read_lib(r#"(kicad_symbol_lib (symbol "C" (symbol "C_x" (text_box "t" (at 0 0 0)))) (symbol "D" (extends "Missing")))"#).unwrap();
        assert!(all.value.iter().all(|d| d.name != "D"));
        assert!(all.warnings.iter().any(|w| w.starts_with("symbol: unrecognised unit name")));
        assert!(all.warnings.iter().any(|w| w.starts_with("symbol: D skipped")));
    }
}
