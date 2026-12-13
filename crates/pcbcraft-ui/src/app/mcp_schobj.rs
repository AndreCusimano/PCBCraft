//! MCP tools for schematic objects: ports, off-sheet connectors, junctions, No-ERC markers,
//! buses and bus entries, sheet symbols with their entries, text, notes and drawings. Edits go
//! through `mcp_edit_sheet`, so they are one undo step each.

use super::*;
use serde_json::{json, Value};

type R = Result<Value, String>;

fn arg_f(a: &Value, k: &str) -> Option<f32> {
    a.get(k).and_then(Value::as_f64).map(|v| v as f32)
}

fn need_f(a: &Value, k: &str) -> Result<f32, String> {
    arg_f(a, k).ok_or_else(|| format!("'{k}' (a number) is required"))
}

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn need_str(a: &Value, k: &str) -> Result<String, String> {
    arg_str(a, k).map(str::to_string).ok_or_else(|| format!("'{k}' is required"))
}

/// Quarter turns from "rotation" (degrees, or quarter turns when small). Missing means 0.
fn rot_arg(a: &Value) -> u8 {
    match a.get("rotation").and_then(Value::as_f64) {
        Some(r) => {
            let q = if r.abs() > 3.0 { (r / 90.0).round() } else { r.round() };
            (q as i64).rem_euclid(4) as u8
        }
        None => 0,
    }
}

fn io_arg(a: &Value) -> Result<PortIo, String> {
    match arg_str(a, "io").map(str::to_ascii_lowercase).as_deref() {
        None | Some("unspecified") => Ok(PortIo::Unspecified),
        Some("input") => Ok(PortIo::Input),
        Some("output") => Ok(PortIo::Output),
        Some("bidirectional" | "bidi" | "io") => Ok(PortIo::Bidirectional),
        Some(other) => Err(format!("Unknown io '{other}' (input, output, bidirectional, unspecified)")),
    }
}

fn side_arg(s: &str) -> Result<EntrySide, String> {
    match s.to_ascii_lowercase().as_str() {
        "left" => Ok(EntrySide::Left),
        "right" => Ok(EntrySide::Right),
        "top" => Ok(EntrySide::Top),
        "bottom" => Ok(EntrySide::Bottom),
        other => Err(format!("Unknown side '{other}' (left, right, top, bottom)")),
    }
}

/// `points` as a list of [x, y] with at least `min` entries.
fn points_arg(a: &Value, min: usize) -> Result<Vec<[f32; 2]>, String> {
    let pts: Vec<[f32; 2]> = a
        .get("points")
        .and_then(Value::as_array)
        .ok_or("'points' must be a list of [x, y]")?
        .iter()
        .filter_map(|p| {
            let p = p.as_array()?;
            Some([p.first()?.as_f64()? as f32, p.get(1)?.as_f64()? as f32])
        })
        .collect();
    if pts.len() < min {
        return Err(format!("At least {min} [x, y] points are needed"));
    }
    Ok(pts)
}

fn doc_prop() -> Value {
    json!({"type": "string", "description": "Schematic document name or id; defaults to the open schematic"})
}

fn num(desc: &str) -> Value {
    json!({"type": "number", "description": desc})
}

fn text(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    let io = json!({"type": "string", "enum": ["input", "output", "bidirectional", "unspecified"], "description": "Electrical type"});
    let entries = json!({
        "type": "array",
        "description": "Entries on the edges of the symbol",
        "items": {"type": "object", "properties": {
            "name": text("Entry name; matches the port of the same name on the child sheet"),
            "side": {"type": "string", "enum": ["left", "right", "top", "bottom"]},
            "offset": num("Distance along the side from the symbol's top-left corner, sheet units"),
            "io": io.clone(),
        }, "required": ["name", "side", "offset"]},
    });
    let style_props = json!({
        "align": {"type": "string", "enum": ["Left", "Center", "Right"], "description": "Horizontal anchor (texts and notes)"},
        "valign": {"type": "string", "enum": ["Top", "Middle", "Bottom"], "description": "Vertical anchor (texts and notes)"},
        "color": {"description": "\"#rrggbb\" or \"#rrggbbaa\"; null = layer colour"},
        "size": num("Height in sheet units (texts: their size field; labels, ports, notes and designators: this style)"),
        "font": {"type": "string", "enum": ["", "Mono"], "description": "\"\" = default font, \"Mono\" = monospace"},
        "bold": {"type": "boolean"},
        "italic": {"type": "boolean", "description": "Leans the text on the sheet; plots keep their stroke font"},
    });
    vec![
        t(
            "set_text_style",
            "Sets the look of a schematic text or object: anchor, colour, size, font, bold and italic. Only the given fields change. The anchor is the square of the text box (or body) that sits on the object's point: the point (connection point) does not move, the text turns around it. Target: \"text:<n>\", \"note:<n>\", \"label:<n>\" (net label), \"port:<n>\", \"offsheet:<n>\" (off-sheet connector), \"power:<n>\" (power port, <n> = index in the sheet's parts) or \"part:<designator>:designator\" / \"part:<designator>:comment\".",
            json!({"document": doc_prop(), "target": text("What to style, e.g. text:3 or part:R1:designator"),
                   "style": {"type": "object", "description": "The fields to set", "properties": style_props}}),
            &["target", "style"],
        ),
        t(
            "place_port",
            "Place a port on a schematic: connects the net to other sheets by name (flat), or to a sheet symbol entry (hierarchical).",
            json!({"document": doc_prop(), "x": num("Connection point, sheet units"), "y": num("Connection point, sheet units"),
                   "name": text("Net name"), "io": io.clone(), "rotation": num("Degrees or quarter turns"), "width": num("Body length, sheet units (default 40)")}),
            &["x", "y", "name"],
        ),
        t(
            "place_off_sheet",
            "Place an off-sheet connector: joins nets with the same name across the sheets of one level.",
            json!({"document": doc_prop(), "x": num("Connection point, sheet units"), "y": num("Connection point, sheet units"),
                   "name": text("Net name"), "rotation": num("Degrees or quarter turns")}),
            &["x", "y", "name"],
        ),
        t(
            "place_junction",
            "Place a junction dot where wires meet.",
            json!({"document": doc_prop(), "x": num("Sheet units"), "y": num("Sheet units")}),
            &["x", "y"],
        ),
        t(
            "place_no_erc",
            "Place a No-ERC marker: ERC reports nothing for a pin or wire end at this point.",
            json!({"document": doc_prop(), "x": num("Sheet units"), "y": num("Sheet units")}),
            &["x", "y"],
        ),
        t(
            "place_bus",
            "Draw a bus: a thick polyline that carries several nets (name the bus labels separately).",
            json!({"document": doc_prop(), "points": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "minItems": 2, "description": "List of [x, y] points"}}),
            &["points"],
        ),
        t(
            "place_bus_entry",
            "Place a bus entry: a 45 degree segment from a point on a bus (x1, y1) to a wire end (x2, y2).",
            json!({"document": doc_prop(), "x1": num("Start, on the bus"), "y1": num("Start, on the bus"), "x2": num("End, where the wire starts"), "y2": num("End, where the wire starts")}),
            &["x1", "y1", "x2", "y2"],
        ),
        t(
            "place_sheet_symbol",
            "Place a sheet symbol: a box that stands for a child schematic in the same project, with optional entries on its edges.",
            json!({"document": doc_prop(), "x": num("Top-left corner"), "y": num("Top-left corner"), "w": num("Width, sheet units"), "h": num("Height, sheet units"),
                   "designator": text("e.g. U1"), "child": text("Child document name, e.g. Power.SchDoc"), "entries": entries}),
            &["x", "y", "w", "h", "designator"],
        ),
        t(
            "place_text",
            "Place a text string on a schematic.",
            json!({"document": doc_prop(), "x": num("Bottom-left corner, sheet units"), "y": num("Sheet units"), "text": text("The text"),
                   "size": num("Text height, sheet units (default 8)"), "rotation": num("Degrees or quarter turns")}),
            &["x", "y", "text"],
        ),
        t(
            "place_note",
            "Place a note: a box with wrapped text.",
            json!({"document": doc_prop(), "x": num("Top-left corner"), "y": num("Top-left corner"), "w": num("Width, sheet units"), "h": num("Height, sheet units"), "text": text("The note")}),
            &["x", "y", "w", "h", "text"],
        ),
        t(
            "place_drawing",
            "Place a drawing object: line (points), rect (x, y, w, h), polygon (points), ellipse (x, y, rx, ry), arc (x, y, r, start_deg, end_deg), circle (x, y, r), elliptical arc (x, y, rx, ry, start_deg, end_deg), round rect (x, y, w, h, rx, ry) or bezier (points: 4 for one curve, then 3 more per curve).",
            json!({"document": doc_prop(), "kind": {"type": "string", "enum": ["line", "rect", "polygon", "ellipse", "arc", "circle", "ellarc", "roundrect", "bezier"]},
                   "points": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "description": "[x, y] points for line, polygon and bezier"},
                   "x": num("Corner (rect), centre (ellipse, arc)"), "y": num("Corner (rect), centre (ellipse, arc)"),
                   "w": num("Rect width"), "h": num("Rect height"), "rx": num("Ellipse radius"), "ry": num("Ellipse radius"),
                   "r": num("Arc radius"), "start_deg": num("Arc start angle"), "end_deg": num("Arc end angle"),
                   "filled": {"type": "boolean"}, "width": num("Line width (line only, default 1)")}),
            &["kind"],
        ),
        t(
            "set_part_text_visibility",
            "Show or hide the texts of a placed schematic part: its designator, its comment and parameters (a parameter shown is drawn as its value under the comment). One undo step.",
            json!({"document": doc_prop(), "designator": text("Designator of the part, e.g. R1"),
                   "designator_visible": {"type": "boolean", "description": "Draw the designator text"},
                   "comment_visible": {"type": "boolean", "description": "Draw the comment text"},
                   "params": {"type": "object", "additionalProperties": {"type": "boolean"}, "description": "Parameter name -> shown"}}),
            &["designator"],
        ),
        t(
            "set_part_type",
            "Set the Type of a placed schematic part: standard, do_not_place (stays in the BOM marked DNP, left out of the Pick&Place, red cross on the sheet) or not_in_bom (left out of the BOM, red cross on the sheet). One undo step.",
            json!({"document": doc_prop(), "designator": text("Designator of the part, e.g. R1"),
                   "type": {"type": "string", "enum": ["standard", "do_not_place", "not_in_bom"]}}),
            &["designator", "type"],
        ),
        t(
            "get_sheet_objects",
            "List the schematic objects other than parts and wires: junctions, No-ERC markers, ports, off-sheet connectors, buses, bus entries, sheet symbols with entries, texts, notes and drawings.",
            json!({"document": doc_prop()}),
            &[],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_schobj(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "place_port"
            | "place_off_sheet"
            | "place_junction"
            | "place_no_erc"
            | "place_bus"
            | "place_bus_entry"
            | "place_sheet_symbol"
            | "place_text"
            | "place_note"
            | "place_drawing"
            | "get_sheet_objects"
            | "set_part_text_visibility"
            | "set_part_type"
            | "set_text_style" => self.schobj(tool, a),
            _ => return None,
        })
    }

    fn schobj(&mut self, tool: &str, a: &Value) -> R {
        let id = self.mcp_find_doc(a, Some(1))?;
        match tool {
            "set_part_type" => {
                let des = need_str(a, "designator")?;
                let name = need_str(a, "type")?;
                let ty = PartType::parse(&name).ok_or_else(|| format!("Unknown type '{name}': use standard, do_not_place or not_in_bom"))?;
                self.mcp_edit_sheet(id, |s| {
                    let part = s
                        .parts
                        .iter_mut()
                        .find(|p| p.designator.eq_ignore_ascii_case(&des))
                        .ok_or_else(|| format!("No part with designator '{des}'"))?;
                    part.bom_type = ty;
                    Ok(json!({"designator": part.designator, "type": ty.label()}))
                })
            }
            "set_text_style" => {
                let target = need_str(a, "target")?;
                let patch = a.get("style").and_then(Value::as_object).cloned().ok_or("'style' (an object) is required")?;
                self.mcp_edit_sheet(id, |s| {
                    let sel = text_target(s, &target)?;
                    let legacy = crate::sheet::text_style::legacy_align(s, sel);
                    let own = crate::sheet::text_style::slot(s, sel)
                        .map(|x| x.clone())
                        .ok_or_else(|| format!("'{target}' is not a text"))?;
                    let mut v = serde_json::to_value(own.clone().unwrap_or(TextStyle {
                        align: legacy.0,
                        valign: legacy.1,
                        ..TextStyle::default()
                    }))
                    .map_err(|e| e.to_string())?;
                    for (k, val) in &patch {
                        const KEYS: [&str; 7] = ["align", "valign", "color", "size", "font", "bold", "italic"];
                        if !KEYS.contains(&k.as_str()) {
                            return Err(format!("Unknown style field '{k}' ({})", KEYS.join(", ")));
                        }
                        v[k.as_str()] = match (k.as_str(), val) {
                            ("color", Value::String(hex)) => hex_colour(hex)?,
                            ("align" | "valign", Value::String(x)) => Value::String(capitalised(x)),
                            _ => val.clone(),
                        };
                    }
                    let style: TextStyle = serde_json::from_value(v).map_err(|e| format!("style: {e}"))?;
                    if let Some(slot) = crate::sheet::text_style::slot(s, sel) {
                        *slot = Some(style.clone());
                    }
                    Ok(json!({"target": target, "style": style}))
                })
            }
            "set_part_text_visibility" => {
                let des = need_str(a, "designator")?;
                let (dv, cv) = (
                    a.get("designator_visible").and_then(Value::as_bool),
                    a.get("comment_visible").and_then(Value::as_bool),
                );
                let params: Vec<(String, bool)> = a
                    .get("params")
                    .and_then(Value::as_object)
                    .map(|m| m.iter().filter_map(|(k, v)| v.as_bool().map(|b| (k.clone(), b))).collect())
                    .unwrap_or_default();
                self.mcp_edit_sheet(id, |s| {
                    let part = s.parts.iter_mut().find(|p| p.designator.eq_ignore_ascii_case(&des)).ok_or_else(|| format!("No part with designator '{des}'"))?;
                    for (name, _) in &params {
                        if !part.params.iter().any(|(k, _)| k.eq_ignore_ascii_case(name)) {
                            return Err(format!("Part {des} has no parameter '{name}'"));
                        }
                    }
                    if let Some(v) = dv {
                        part.hide_designator = !v;
                    }
                    if let Some(v) = cv {
                        part.hide_comment = !v;
                    }
                    for (name, on) in &params {
                        crate::sheet::part_text::set_param_shown(part, name, *on);
                    }
                    Ok(json!({"designator": part.designator, "designator_visible": !part.hide_designator, "comment_visible": !part.hide_comment, "shown_params": part.shown_params}))
                })
            }
            "place_port" => {
                let (x, y, name, io) = (need_f(a, "x")?, need_f(a, "y")?, need_str(a, "name")?, io_arg(a)?);
                let rot = rot_arg(a);
                let width = arg_f(a, "width").unwrap_or(40.0);
                self.mcp_edit_sheet(id, |s| {
                    s.ports.push(Port {
                        locked: false,
                        pos: [x, y],
                        name: name.clone(),
                        io,
                        rot,
                        width,
                        style: None,
                    });
                    Ok(json!({"placed": name, "index": s.ports.len() - 1}))
                })
            }
            "place_off_sheet" => {
                let (x, y, name) = (need_f(a, "x")?, need_f(a, "y")?, need_str(a, "name")?);
                let rot = rot_arg(a);
                self.mcp_edit_sheet(id, |s| {
                    s.off_sheets.push(OffSheet {
                        locked: false,
                        pos: [x, y],
                        name: name.clone(),
                        rot,
                        style: None,
                    });
                    Ok(json!({"placed": name, "index": s.off_sheets.len() - 1}))
                })
            }
            "place_junction" => {
                let (x, y) = (need_f(a, "x")?, need_f(a, "y")?);
                self.mcp_edit_sheet(id, |s| {
                    s.junctions.push(Junction::at([x, y]));
                    Ok(json!({"placed": "junction", "index": s.junctions.len() - 1}))
                })
            }
            "place_no_erc" => {
                let (x, y) = (need_f(a, "x")?, need_f(a, "y")?);
                self.mcp_edit_sheet(id, |s| {
                    s.no_ercs.push(NoErc {
                        color: None,
                        locked: false,
                        suppress: vec![],
                        pos: [x, y],
                    });
                    Ok(json!({"placed": "no_erc", "index": s.no_ercs.len() - 1}))
                })
            }
            "place_bus" => {
                let pts = points_arg(a, 2)?;
                self.mcp_edit_sheet(id, |s| {
                    s.buses.push(Bus {
                        color: None,
                        locked: false,
                        width: Default::default(),
                        points: pts.clone(),
                    });
                    Ok(json!({"placed": "bus", "points": pts.len(), "index": s.buses.len() - 1}))
                })
            }
            "place_bus_entry" => {
                let (x1, y1, x2, y2) = (need_f(a, "x1")?, need_f(a, "y1")?, need_f(a, "x2")?, need_f(a, "y2")?);
                self.mcp_edit_sheet(id, |s| {
                    s.bus_entries.push(BusEntry {
                        locked: false,
                        a: [x1, y1],
                        b: [x2, y2],
                    });
                    Ok(json!({"placed": "bus_entry", "index": s.bus_entries.len() - 1}))
                })
            }
            "place_sheet_symbol" => {
                let (x, y, w, h) = (need_f(a, "x")?, need_f(a, "y")?, need_f(a, "w")?, need_f(a, "h")?);
                if w <= 0.0 || h <= 0.0 {
                    return Err("'w' and 'h' must be positive".into());
                }
                let designator = need_str(a, "designator")?;
                let child = arg_str(a, "child").unwrap_or("").to_string();
                let mut entries = vec![];
                if let Some(list) = a.get("entries").and_then(Value::as_array) {
                    for e in list {
                        let name = arg_str(e, "name").ok_or("each entry needs a 'name'")?.to_string();
                        let side = side_arg(arg_str(e, "side").ok_or("each entry needs a 'side'")?)?;
                        let offset = arg_f(e, "offset").unwrap_or(0.0);
                        entries.push(SheetEntry {
                            name,
                            side,
                            offset,
                            io: io_arg(e)?,
                            len: None,
                        });
                    }
                }
                self.mcp_edit_sheet(id, |s| {
                    s.sheet_symbols.push(SheetSymbol {
                        locked: false,
                        pos: [x, y],
                        size: [w, h],
                        designator: designator.clone(),
                        child: child.clone(),
                        entries: entries.clone(),
                        colours: Default::default(),
                        link: Default::default(),
                    });
                    Ok(json!({"placed": designator, "entries": entries.len(), "index": s.sheet_symbols.len() - 1}))
                })
            }
            "place_text" => {
                let (x, y, text) = (need_f(a, "x")?, need_f(a, "y")?, need_str(a, "text")?);
                let size = arg_f(a, "size").unwrap_or(8.0);
                let rot = rot_arg(a);
                self.mcp_edit_sheet(id, |s| {
                    s.texts.push(SchText {
                        locked: false,
                        pos: [x, y],
                        text: text.clone(),
                        size,
                        rot,
                        style: None,
                    });
                    Ok(json!({"placed": text, "index": s.texts.len() - 1}))
                })
            }
            "place_note" => {
                let (x, y, w, h) = (need_f(a, "x")?, need_f(a, "y")?, need_f(a, "w")?, need_f(a, "h")?);
                let text = need_str(a, "text")?;
                self.mcp_edit_sheet(id, |s| {
                    s.notes.push(SchNote {
                        locked: false,
                        collapsed: false,
                        fill: None,
                        border: None,
                        min: [x, y],
                        max: [x + w, y + h],
                        text: text.clone(),
                        style: None,
                    });
                    Ok(json!({"placed": "note", "index": s.notes.len() - 1}))
                })
            }
            "place_drawing" => {
                let d = drawing_arg(a)?;
                self.mcp_edit_sheet(id, |s| {
                    s.drawings.push(d.clone());
                    Ok(json!({"placed": "drawing", "index": s.drawings.len() - 1}))
                })
            }
            "get_sheet_objects" => {
                let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
                let DocKind::Sheet(s) = &d.kind else { return Err("Not a schematic".into()) };
                Ok(json!({
                    "document": d.name,
                    "junctions": serde_json::to_value(&s.junctions).map_err(|e| e.to_string())?,
                    "no_ercs": serde_json::to_value(&s.no_ercs).map_err(|e| e.to_string())?,
                    "ports": serde_json::to_value(&s.ports).map_err(|e| e.to_string())?,
                    "off_sheets": serde_json::to_value(&s.off_sheets).map_err(|e| e.to_string())?,
                    "buses": serde_json::to_value(&s.buses).map_err(|e| e.to_string())?,
                    "bus_entries": serde_json::to_value(&s.bus_entries).map_err(|e| e.to_string())?,
                    "sheet_symbols": serde_json::to_value(&s.sheet_symbols).map_err(|e| e.to_string())?,
                    "texts": serde_json::to_value(&s.texts).map_err(|e| e.to_string())?,
                    "notes": serde_json::to_value(&s.notes).map_err(|e| e.to_string())?,
                    "drawings": serde_json::to_value(&s.drawings).map_err(|e| e.to_string())?,
                }))
            }
            other => Err(format!("Unknown tool {other}")),
        }
    }
}

/// The object a `set_text_style` target names: "text:<n>", "note:<n>", "label:<n>", "port:<n>", "offsheet:<n>",
/// "power:<n>" (a power port, by its index in the parts) or "part:<designator>:designator" / "part:<designator>:comment".
/// Index checked against the sheet.
fn text_target(s: &Sheet, target: &str) -> Result<Sel, String> {
    let bits: Vec<&str> = target.split(':').map(str::trim).collect();
    let index = |n: &str, len: usize, what: &str| -> Result<usize, String> {
        let i: usize = n.parse().map_err(|_| format!("'{target}': the index must be a number"))?;
        if i < len {
            Ok(i)
        } else {
            Err(format!("No {what} {i} (the sheet has {len})"))
        }
    };
    match bits.as_slice() {
        ["text", n] => Ok(Sel::Text(index(n, s.texts.len(), "text")?)),
        ["note", n] => Ok(Sel::Note(index(n, s.notes.len(), "note")?)),
        ["label", n] => Ok(Sel::Label(index(n, s.labels.len(), "net label")?)),
        ["port", n] => Ok(Sel::Port(index(n, s.ports.len(), "port")?)),
        ["offsheet", n] => Ok(Sel::OffSheet(index(n, s.off_sheets.len(), "off-sheet connector")?)),
        ["power", n] => {
            let i = index(n, s.parts.len(), "part")?;
            if s.is_power(&s.parts[i]) {
                Ok(Sel::Part(i))
            } else {
                Err(format!("Part {i} is not a power port"))
            }
        }
        ["part", des, kind] => {
            let i = s
                .parts
                .iter()
                .position(|p| p.designator.eq_ignore_ascii_case(des))
                .ok_or_else(|| format!("No part with designator '{des}'"))?;
            match *kind {
                "designator" => Ok(Sel::PartText(i, crate::sheet::part_text::PartTextKind::Designator)),
                "comment" => Ok(Sel::PartText(i, crate::sheet::part_text::PartTextKind::Comment)),
                other => Err(format!("Unknown part text '{other}' (designator, comment)")),
            }
        }
        _ => Err(format!(
            "Unknown target '{target}': use text:<n>, note:<n>, label:<n>, port:<n>, offsheet:<n>, power:<n> or part:<designator>:designator|comment"
        )),
    }
}

/// `#rrggbb` or `#rrggbbaa` as the RGBA array a style keeps.
fn hex_colour(hex: &str) -> Result<Value, String> {
    let h = hex.trim_start_matches('#');
    let byte = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("zz"), 16).map_err(|_| format!("Bad colour '{hex}' (use #rrggbb)"));
    match h.len() {
        6 => Ok(json!([byte(0)?, byte(2)?, byte(4)?, 255])),
        8 => Ok(json!([byte(0)?, byte(2)?, byte(4)?, byte(6)?])),
        _ => Err(format!("Bad colour '{hex}' (use #rrggbb)")),
    }
}

/// "left" -> "Left": the anchor names as the model spells them.
fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect(),
        None => String::new(),
    }
}

/// A drawing from the `place_drawing` arguments.
fn drawing_arg(a: &Value) -> Result<SchDrawing, String> {
    let filled = a.get("filled").and_then(Value::as_bool).unwrap_or(false);
    Ok(match need_str(a, "kind")?.to_ascii_lowercase().as_str() {
        "line" => SchDrawing::Line {
            color: None,
            ext: Default::default(),
            points: points_arg(a, 2)?,
            width: arg_f(a, "width").unwrap_or(1.0),
        },
        "polygon" => SchDrawing::Polygon {
            color: None,
            ext: Default::default(),
            width: 1.0,
            points: points_arg(a, 3)?,
            filled,
        },
        "rect" => {
            let (x, y, w, h) = (need_f(a, "x")?, need_f(a, "y")?, need_f(a, "w")?, need_f(a, "h")?);
            SchDrawing::Rect {
                color: None,
                ext: Default::default(),
                width: 1.0,
                min: [x, y],
                max: [x + w, y + h],
                filled,
            }
        }
        "ellipse" => {
            let (x, y) = (need_f(a, "x")?, need_f(a, "y")?);
            SchDrawing::Ellipse {
                color: None,
                ext: Default::default(),
                width: 1.0,
                c: [x, y],
                r: [need_f(a, "rx")?, need_f(a, "ry")?],
                filled,
            }
        }
        "arc" => {
            let (x, y) = (need_f(a, "x")?, need_f(a, "y")?);
            SchDrawing::Arc {
                color: None,
                ext: Default::default(),
                width: 1.0,
                c: [x, y],
                r: need_f(a, "r")?,
                start_deg: need_f(a, "start_deg")?,
                end_deg: need_f(a, "end_deg")?,
            }
        }
        "circle" => SchDrawing::Circle {
            ext: Default::default(),
            c: [need_f(a, "x")?, need_f(a, "y")?],
            r: need_f(a, "r")?,
            filled,
            width: arg_f(a, "width").unwrap_or(1.0),
            color: None,
        },
        "ellarc" => SchDrawing::EllArc {
            ext: Default::default(),
            c: [need_f(a, "x")?, need_f(a, "y")?],
            r: [need_f(a, "rx")?, need_f(a, "ry")?],
            start_deg: need_f(a, "start_deg")?,
            end_deg: need_f(a, "end_deg")?,
            width: arg_f(a, "width").unwrap_or(1.0),
            color: None,
        },
        "roundrect" => {
            let (x, y, w, h) = (need_f(a, "x")?, need_f(a, "y")?, need_f(a, "w")?, need_f(a, "h")?);
            SchDrawing::RoundRect {
                ext: Default::default(),
                min: [x, y],
                max: [x + w, y + h],
                rx: need_f(a, "rx")?,
                ry: need_f(a, "ry")?,
                filled,
                width: arg_f(a, "width").unwrap_or(1.0),
                color: None,
            }
        }
        "bezier" => {
            let points = points_arg(a, 4)?;
            if points.len() < 4 || (points.len() - 1) % 3 != 0 {
                return Err("A bezier needs 4 points, then 3 more for each further curve".into());
            }
            SchDrawing::Bezier {
                ext: Default::default(),
                points,
                width: arg_f(a, "width").unwrap_or(1.0),
                color: None,
            }
        }
        other => {
            return Err(format!(
                "Unknown drawing kind '{other}' (line, rect, polygon, ellipse, arc, circle, ellarc, roundrect, bezier)"
            ))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_and_side_names_parse() {
        assert_eq!(io_arg(&json!({"io": "Bidi"})).unwrap(), PortIo::Bidirectional);
        assert_eq!(io_arg(&json!({})).unwrap(), PortIo::Unspecified);
        assert!(io_arg(&json!({"io": "sideways"})).is_err());
        assert_eq!(side_arg("TOP").unwrap(), EntrySide::Top);
        assert!(side_arg("middle").is_err());
    }

    #[test]
    fn rotation_accepts_degrees_and_quarter_turns() {
        assert_eq!(rot_arg(&json!({"rotation": 90})), 1);
        assert_eq!(rot_arg(&json!({"rotation": 2})), 2);
        assert_eq!(rot_arg(&json!({"rotation": -90})), 3);
        assert_eq!(rot_arg(&json!({})), 0);
    }

    #[test]
    fn drawing_kinds_build_the_matching_object() {
        let rect = drawing_arg(&json!({"kind": "rect", "x": 1, "y": 2, "w": 10, "h": 4})).unwrap();
        assert_eq!(
            rect,
            SchDrawing::Rect {
                color: None,
                ext: Default::default(),
                width: 1.0,
                min: [1.0, 2.0],
                max: [11.0, 6.0],
                filled: false
            }
        );
        let arc = drawing_arg(&json!({"kind": "arc", "x": 0, "y": 0, "r": 5, "start_deg": 0, "end_deg": 90})).unwrap();
        assert!(matches!(arc, SchDrawing::Arc { r, .. } if r == 5.0));
        assert!(
            drawing_arg(&json!({"kind": "polygon", "points": [[0, 0], [1, 1]]})).is_err(),
            "a polygon needs three points"
        );
        assert!(drawing_arg(&json!({"kind": "star"})).is_err());
    }
}
