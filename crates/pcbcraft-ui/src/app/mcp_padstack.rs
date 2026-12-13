//! MCP tools for padstack. Add tool schemas to `tools()` and handle them in `call_padstack`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::padgeom;
use crate::lib_edit as le;
use crate::model::{Layer, PadShape, PadStack};
use crate::units::{Nm, Pt};
use serde_json::{json, Value};

type R = Result<Value, String>;

fn req_str<'a>(a: &'a Value, k: &str) -> Result<&'a str, String> {
    a.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("'{k}' is required"))
}

/// A pad number: a JSON string or a whole number.
fn number_arg(a: &Value, k: &str) -> Result<String, String> {
    match a.get(k) {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.trim().to_string()),
        Some(Value::Number(n)) => Ok(n.to_string()),
        _ => Err(format!("'{k}' is required (a pad number)")),
    }
}

/// `[w, h]` in mm.
fn mm_pair(v: &Value, what: &str) -> Result<[Nm; 2], String> {
    let arr = v.as_array().ok_or_else(|| format!("{what} must be [w, h] in mm"))?;
    match (arr.first().and_then(Value::as_f64), arr.get(1).and_then(Value::as_f64), arr.len()) {
        (Some(w), Some(h), 2) => Ok([Nm::from_mm(w), Nm::from_mm(h)]),
        _ => Err(format!("{what} must be [w, h] in mm")),
    }
}

/// `[[x, y], ...]` in mm, as nanometre points.
fn mm_points(v: &Value) -> Result<Vec<Pt>, String> {
    let arr = v.as_array().ok_or("'points' must be a list of [x, y] points in mm")?;
    arr.iter()
        .map(|p| {
            match p
                .as_array()
                .map(|c| (c.first().and_then(Value::as_f64), c.get(1).and_then(Value::as_f64), c.len()))
            {
                Some((Some(x), Some(y), 2)) => Ok([Nm::from_mm(x), Nm::from_mm(y)]),
                _ => Err("'points' must be a list of [x, y] points in mm".to_string()),
            }
        })
        .collect()
}

/// One copper entry of a pad stack: `{"shape": "slot", "size": [w, h]}`. Stack copper takes the pad's corner radius.
fn stack_entry(v: &Value, what: &str) -> Result<(PadShape, [Nm; 2]), String> {
    let shape_name = v.get("shape").and_then(Value::as_str).ok_or_else(|| format!("{what}: 'shape' is required"))?;
    let shape = le::pad_shape_from_str(shape_name).ok_or_else(|| format!("{what}: unknown pad shape '{shape_name}'"))?;
    let size = mm_pair(v.get("size").ok_or_else(|| format!("{what}: 'size' is required"))?, &format!("{what} size"))?;
    Ok((shape, size))
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Document file name or id; defaults to the open PCB"});
    let schema = |props: Value, required: &[&str]| json!({"type": "object", "properties": props, "required": required});
    let entry = json!({
        "type": "object",
        "properties": {
            "shape": {"type": "string", "description": "rect, round, slot, custom or roundrect"},
            "size": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2, "description": "[w, h] in mm"},
            "ratio_pct": {"type": "integer", "minimum": 0, "maximum": 100, "description": "roundrect: percent of the smaller side (default 25); stack copper takes the pad corner radius"},
        },
        "required": ["shape", "size"],
    });
    vec![
        json!({
            "name": "set_pad_stack",
            "description": "Set the inner and bottom copper of a through pad of a footprint definition on this board (its shape and size per copper position). Omit both 'inner' and 'bottom' to remove the stack. The footprint's own shape/size is the copper on the component side. Undoable.",
            "inputSchema": schema(json!({
                "document": doc.clone(),
                "footprint": {"type": "string", "description": "Footprint definition name on this board (e.g. DIP-8)"},
                "pad": {"type": ["string", "integer"], "description": "Pad number"},
                "inner": entry.clone(),
                "bottom": entry,
                "remove_unused_inner": {"type": "boolean", "description": "Drop the inner ring where no track, via or plane of the pad's net touches it"},
            }), &["footprint", "pad"]),
        }),
        json!({
            "name": "set_pad_custom_shape",
            "description": "Set a custom outline for a pad of a footprint definition on this board: points in mm relative to the pad centre, before the pad's rotation. An empty list removes the outline. Undoable.",
            "inputSchema": schema(json!({
                "document": doc.clone(),
                "footprint": {"type": "string", "description": "Footprint definition name on this board"},
                "pad": {"type": ["string", "integer"], "description": "Pad number"},
                "points": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "description": "Outline points [x, y] in mm, relative to the pad centre (at least 3, or empty)"},
            }), &["footprint", "pad", "points"]),
        }),
        json!({
            "name": "get_pad_shape",
            "description": "The copper, mask or paste shape of a pad of a placed footprint on one layer, as polygons in board mm (outer ring and holes). Empty when the pad has nothing on that layer.",
            "inputSchema": schema(json!({
                "document": doc,
                "designator": {"type": "string", "description": "Designator of the placed footprint (e.g. U1)"},
                "pad": {"type": ["string", "integer"], "description": "Pad number"},
                "layer": {"type": "string", "description": "Layer name, e.g. 'Top Layer', 'Bottom Layer', 'Mid-Layer 1', 'Top Solder'"},
            }), &["designator", "pad", "layer"]),
        }),
    ]
}

fn pts_mm(ring: &[Pt]) -> Value {
    Value::Array(ring.iter().map(|p| json!([p[0].mm64(), p[1].mm64()])).collect())
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_padstack(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "set_pad_stack" | "set_pad_custom_shape" | "get_pad_shape" => Some(self.padstack_call(tool, a)),
            _ => None,
        }
    }

    fn padstack_call(&mut self, tool: &str, a: &Value) -> R {
        let id = self.mcp_find_doc(a, Some(2))?;
        match tool {
            "set_pad_stack" => {
                let name = req_str(a, "footprint")?.to_string();
                let pad = number_arg(a, "pad")?;
                let inner = a.get("inner").filter(|v| !v.is_null()).map(|v| stack_entry(v, "inner")).transpose()?;
                let bottom = a.get("bottom").filter(|v| !v.is_null()).map(|v| stack_entry(v, "bottom")).transpose()?;
                let remove = a.get("remove_unused_inner").and_then(Value::as_bool).unwrap_or(false);
                self.mcp_edit_pcb(id, |pcb| {
                    let def = pcb
                        .fp_defs
                        .get_mut(&name)
                        .ok_or_else(|| format!("No footprint definition '{name}' on this board"))?;
                    // A missing entry keeps the pad's own shape and size at that position.
                    let own = def
                        .pads
                        .iter()
                        .find(|p| p.number == pad)
                        .map(|p| (p.shape, p.size))
                        .ok_or_else(|| format!("No pad {pad} in {name}"))?;
                    let stack = match (inner, bottom) {
                        (None, None) => None,
                        (i, b) => Some(PadStack {
                            inner: i.unwrap_or(own),
                            bottom: b.unwrap_or(own),
                            remove_unused_inner: remove,
                        }),
                    };
                    let has_stack = stack.is_some();
                    le::set_pad_stack(def, &pad, stack)?;
                    Ok(json!({"footprint": name, "pad": pad, "stack": has_stack}))
                })
            }
            "set_pad_custom_shape" => {
                let name = req_str(a, "footprint")?.to_string();
                let pad = number_arg(a, "pad")?;
                let points = mm_points(a.get("points").ok_or("'points' is required")?)?;
                let n = points.len();
                self.mcp_edit_pcb(id, |pcb| {
                    let def = pcb
                        .fp_defs
                        .get_mut(&name)
                        .ok_or_else(|| format!("No footprint definition '{name}' on this board"))?;
                    le::set_pad_custom(def, &pad, points)?;
                    Ok(json!({"footprint": name, "pad": pad, "custom_points": n}))
                })
            }
            "get_pad_shape" => {
                let des = req_str(a, "designator")?;
                let pad = number_arg(a, "pad")?;
                let layer_name = req_str(a, "layer")?;
                let layer = Layer::from_name(layer_name).ok_or_else(|| format!("Unknown layer '{layer_name}'"))?;
                let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
                let DocKind::Pcb(pcb) = &d.kind else { return Err("Not a PCB".into()) };
                let fi = pcb
                    .footprints
                    .iter()
                    .position(|f| f.designator.eq_ignore_ascii_case(des))
                    .ok_or_else(|| format!("No footprint {des} on this board"))?;
                let def = pcb.def_of(&pcb.footprints[fi]).ok_or("Footprint definition missing")?;
                let pi = def.pads.iter().position(|p| p.number == pad).ok_or_else(|| format!("{des} has no pad {pad}"))?;
                let polys: Vec<Value> = padgeom::pad_shape_on(pcb, fi, pi, layer)
                    .iter()
                    .map(|poly| json!({"outer": pts_mm(&poly.outer), "holes": poly.holes.iter().map(|h| pts_mm(h)).collect::<Vec<_>>()}))
                    .collect();
                Ok(json!({"document": d.name, "designator": des, "pad": pad, "layer": layer.name(), "polygons": polys}))
            }
            _ => Err(format!("Unknown tool {tool}")),
        }
    }
}
