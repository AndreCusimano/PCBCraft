//! MCP tools for teardrops and via stitching. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::board::{stitching, teardrop};
use crate::units::{Nm, Pt};
use serde_json::{json, Value};

fn prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

fn num(desc: &str) -> Value {
    json!({"type": "number", "description": desc})
}

/// A length in mm from an optional JSON number.
fn opt_mm(a: &Value, k: &str) -> Result<Option<Nm>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|x| *x > 0.0)
            .map(|x| Some(Nm::from_mm(x)))
            .ok_or_else(|| format!("'{k}' must be a positive number (mm)")),
    }
}

/// `points` as board polygon vertices in mm, when given.
fn opt_area(a: &Value) -> Result<Option<Vec<Pt>>, String> {
    let Some(v) = a.get("points") else {
        return Ok(None);
    };
    let arr = v.as_array().ok_or("'points' must be a list of [x, y] in mm")?;
    let pts: Vec<Pt> = arr
        .iter()
        .map(|p| {
            let p = p.as_array().ok_or("'points' must be a list of [x, y] in mm")?;
            let x = p.first().and_then(Value::as_f64).ok_or("'points' must be a list of [x, y] in mm")?;
            let y = p.get(1).and_then(Value::as_f64).ok_or("'points' must be a list of [x, y] in mm")?;
            Ok([Nm::from_mm(x), Nm::from_mm(y)])
        })
        .collect::<Result<_, String>>()?;
    if pts.len() < 3 {
        return Err("An area needs at least three points".into());
    }
    Ok(Some(pts))
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let document = "PCB file name or id; defaults to the open PCB";
    vec![
        json!({
            "name": "add_teardrops",
            "description": "Add teardrops (tapered copper joins) where tracks meet pads and vias of their net. Replaces the teardrops made before. A teardrop is skipped where it would come closer than the clearance rule to other copper.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "length_ratio": num("Taper length beyond the pad or via edge, as a multiple of the pad or via size (default 1.0)"),
                "width_ratio": num("Width at the pad or via, as a fraction of its size, 0 < w <= 1 (default 1.0)")
            }, "required": []}
        }),
        json!({
            "name": "remove_teardrops",
            "description": "Remove every teardrop of a PCB (the regions the add_teardrops tool made).",
            "inputSchema": {"type": "object", "properties": {"document": prop(document)}, "required": []}
        }),
        json!({
            "name": "stitch_vias",
            "description": "Fill an area (or the whole board, inset by the board outline clearance) with a grid of vias of one net. A via is placed only where it keeps the clearance from other nets' copper and from holes.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "net": prop("Net name, e.g. GND"),
                "pitch": num("Grid pitch in mm"),
                "diameter": num("Via diameter in mm (default: the net class's via size)"),
                "hole": num("Drill diameter in mm (default: the net class's via hole)"),
                "points": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "description": "Optional area outline as [x, y] points in mm; default the whole board"}
            }, "required": ["net", "pitch"]}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_teardrop(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "add_teardrops" => self.mcp_add_teardrops(a),
            "remove_teardrops" => self.mcp_remove_teardrops(a),
            "stitch_vias" => self.mcp_stitch_vias(a),
            _ => return None,
        })
    }

    fn mcp_add_teardrops(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let length = a.get("length_ratio").and_then(Value::as_f64).unwrap_or(1.0);
        let width = a.get("width_ratio").and_then(Value::as_f64).unwrap_or(1.0);
        if !(length > 0.0 && length <= 10.0) {
            return Err("'length_ratio' must be above 0 and at most 10".into());
        }
        if !(width > 0.0 && width <= 1.0) {
            return Err("'width_ratio' must be above 0 and at most 1".into());
        }
        self.mcp_edit_pcb(id, |pcb| {
            let replaced = pcb.regions.iter().filter(|r| r.generated.as_deref() == Some(teardrop::TAG)).count();
            let added = teardrop::add_teardrops(pcb, length, width);
            Ok(json!({"added": added, "replaced": replaced, "length_ratio": length, "width_ratio": width}))
        })
    }

    fn mcp_remove_teardrops(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        self.mcp_edit_pcb(id, |pcb| Ok(json!({"removed": teardrop::remove_teardrops(pcb)})))
    }

    fn mcp_stitch_vias(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let net_name = a
            .get("net")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("'net' (a net name) is required")?;
        let pitch = opt_mm(a, "pitch")?.ok_or("'pitch' (mm, above 0) is required")?;
        let diameter = opt_mm(a, "diameter")?;
        let hole = opt_mm(a, "hole")?;
        let area = opt_area(a)?;
        self.mcp_edit_pcb(id, |pcb| {
            let net = pcb
                .net_by_name(net_name)
                .ok_or_else(|| format!("No net called '{net_name}'. Call get_netlist or get_workspace to see the names."))?;
            let (class_dia, class_hole) = {
                let c = pcb.net_class_of(net);
                (c.via_dia, c.via_hole)
            };
            let dia = diameter.unwrap_or(class_dia);
            let drill = hole.unwrap_or(class_hole);
            if drill >= dia {
                return Err("The hole must be smaller than the via diameter".into());
            }
            let placed = stitching::stitch(pcb, net, area, pitch, dia, drill);
            Ok(json!({
                "net": net_name,
                "vias": placed,
                "pitch_mm": pitch.mm64(),
                "diameter_mm": dia.mm64(),
                "hole_mm": drill.mm64(),
            }))
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tool_schemas_name_the_teardrop_and_stitching_tools() {
        let names: Vec<String> = super::tools().iter().map(|t| t["name"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(names, ["add_teardrops", "remove_teardrops", "stitch_vias"]);
        assert!(super::tools().iter().all(|t| t["inputSchema"]["type"] == "object"));
    }
}
