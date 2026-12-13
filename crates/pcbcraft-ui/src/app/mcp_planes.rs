//! MCP tools for planes. Add tool schemas to `tools()` and handle them in `call_planes`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::planes;
use crate::model::{Layer, NetId, PlaneSplit};
use crate::units::{Nm, Pt};
use serde_json::{json, Value};

fn prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

/// The plane layer named by `layer` (required).
fn layer_arg(a: &Value) -> Result<Layer, String> {
    let s = a
        .get("layer")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("'layer' (e.g. Mid-Layer1) is required")?;
    Layer::from_name(s).ok_or_else(|| format!("Unknown layer '{s}'"))
}

/// The `points` argument as board vertices in mm (at least three).
fn points_arg(a: &Value) -> Result<Vec<Pt>, String> {
    const MSG: &str = "'points' must be a list of at least three [x, y] points in mm";
    let arr = a.get("points").and_then(Value::as_array).ok_or(MSG)?;
    let pts: Vec<Pt> = arr
        .iter()
        .map(|p| {
            let q = p.as_array().ok_or(MSG)?;
            let x = q.first().and_then(Value::as_f64).ok_or(MSG)?;
            let y = q.get(1).and_then(Value::as_f64).ok_or(MSG)?;
            Ok([Nm::from_mm(x), Nm::from_mm(y)])
        })
        .collect::<Result<_, String>>()?;
    if pts.len() < 3 {
        return Err(MSG.into());
    }
    Ok(pts)
}

/// A net name as JSON; null for no net.
fn net_json(pcb: &crate::model::Pcb, id: NetId) -> Value {
    pcb.net(id).map_or(Value::Null, |n| json!(n.name))
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let document = "PCB file name or id; defaults to the open PCB";
    let layer = "Copper layer, e.g. Mid-Layer1 or Bottom";
    vec![
        json!({
            "name": "set_plane_layer",
            "description": "Turn a copper layer into a negative plane (solid copper of one net with clearances around other nets' holes and copper) or back into ordinary copper. The plane net is given by name; an empty name leaves the layer without a net.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "layer": prop(layer),
                "plane": {"type": "boolean", "description": "true = negative plane, false = ordinary copper"},
                "net": prop("Net name of the plane, e.g. GND (optional; kept when omitted)")
            }, "required": ["layer", "plane"]}
        }),
        json!({
            "name": "add_plane_split",
            "description": "Give an area of a plane layer to another net (a split). The area is clipped to the board and a gap of 0.4 mm separates it from the rest of the plane.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "layer": prop(layer),
                "net": prop("Net name of the split area, e.g. VCC"),
                "points": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "description": "Outline of the area as [x, y] points in mm (at least three)"}
            }, "required": ["layer", "net", "points"]}
        }),
        json!({
            "name": "remove_plane_split",
            "description": "Remove one split area of a plane layer. The index is the one get_plane lists.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "index": {"type": "integer", "minimum": 0, "description": "Index of the split in the PCB's split list (see get_plane)"}
            }, "required": ["index"]}
        }),
        json!({
            "name": "get_plane",
            "description": "Describe the plane layers of a PCB: for each, the copper area of every net in mm² and the split areas with their index.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "layer": prop("Only this plane layer (optional; default all plane layers)")
            }, "required": []}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_planes(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "set_plane_layer" => self.mcp_set_plane_layer(a),
            "add_plane_split" => self.mcp_add_plane_split(a),
            "remove_plane_split" => self.mcp_remove_plane_split(a),
            "get_plane" => self.mcp_get_plane(a),
            _ => return None,
        })
    }

    fn mcp_set_plane_layer(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let layer = layer_arg(a)?;
        let plane = a.get("plane").and_then(Value::as_bool).ok_or("'plane' (true or false) is required")?;
        let net_name = a.get("net").and_then(Value::as_str).map(str::trim);
        self.mcp_edit_pcb(id, |pcb| {
            let net = match net_name {
                None => None,
                Some("") => Some(NetId::NONE),
                Some(n) => Some(
                    pcb.net_by_name(n)
                        .ok_or_else(|| format!("No net called '{n}'. Call get_netlist or get_workspace to see the names."))?,
                ),
            };
            let row = pcb
                .stackup
                .layers
                .iter_mut()
                .find(|r| r.kind == crate::model::StackKind::Copper && r.layer == Some(layer))
                .ok_or_else(|| format!("{} is not a copper layer of this stackup", layer.name()))?;
            row.plane = plane;
            if let Some(n) = net {
                row.plane_net = n;
            }
            let plane_net = row.plane_net;
            Ok(json!({
                "layer": layer.name(),
                "plane": plane,
                "plane_net": net_json(pcb, plane_net),
            }))
        })
    }

    fn mcp_add_plane_split(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let layer = layer_arg(a)?;
        let net_name = a
            .get("net")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("'net' (a net name) is required")?;
        let outline = points_arg(a)?;
        self.mcp_edit_pcb(id, |pcb| {
            if !planes::is_plane(pcb, layer) {
                return Err(format!("{} is not a plane layer; call set_plane_layer first", layer.name()));
            }
            let net = pcb
                .net_by_name(net_name)
                .ok_or_else(|| format!("No net called '{net_name}'. Call get_netlist or get_workspace to see the names."))?;
            pcb.plane_splits.push(PlaneSplit { layer, net, outline });
            Ok(json!({"index": pcb.plane_splits.len() - 1, "layer": layer.name(), "net": net_name}))
        })
    }

    fn mcp_remove_plane_split(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let index = a
            .get("index")
            .and_then(Value::as_u64)
            .ok_or("'index' (a split index from get_plane) is required")? as usize;
        self.mcp_edit_pcb(id, |pcb| {
            if index >= pcb.plane_splits.len() {
                return Err(format!("No plane split {index}; the PCB has {}", pcb.plane_splits.len()));
            }
            let s = pcb.plane_splits.remove(index);
            Ok(json!({"removed": index, "layer": s.layer.name(), "net": net_json(pcb, s.net)}))
        })
    }

    fn mcp_get_plane(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let only = if a.get("layer").is_some() { Some(layer_arg(a)?) } else { None };
        let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
        let crate::model::DocKind::Pcb(pcb) = &d.kind else {
            return Err("Not a PCB".into());
        };
        let layers: Vec<Layer> = pcb.stackup.plane_layers().into_iter().filter(|l| only.is_none_or(|o| o == *l)).collect();
        if let Some(o) = only {
            if !layers.contains(&o) {
                return Err(format!("{} is not a plane layer", o.name()));
            }
        }
        let out: Vec<Value> = layers
            .iter()
            .map(|&l| {
                let areas: Vec<Value> = planes::plane_net_areas(pcb, l)
                    .into_iter()
                    .map(|(n, mm2)| json!({"net": net_json(pcb, n), "area_mm2": (mm2 * 1000.0).round() / 1000.0}))
                    .collect();
                let splits: Vec<Value> = pcb
                    .plane_splits
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.layer == l)
                    .map(|(i, s)| {
                        let pts: Vec<Value> = s.outline.iter().map(|p| json!([p[0].mm64(), p[1].mm64()])).collect();
                        json!({"index": i, "net": net_json(pcb, s.net), "points": pts})
                    })
                    .collect();
                json!({
                    "layer": l.name(),
                    "plane_net": net_json(pcb, planes::plane_net(pcb, l)),
                    "areas": areas,
                    "splits": splits,
                })
            })
            .collect();
        Ok(json!({"document": d.name, "planes": out}))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tool_schemas_name_the_plane_tools() {
        let names: Vec<String> = super::tools().iter().map(|t| t["name"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(names, ["set_plane_layer", "add_plane_split", "remove_plane_split", "get_plane"]);
        assert!(super::tools().iter().all(|t| t["inputSchema"]["type"] == "object"));
    }
}
