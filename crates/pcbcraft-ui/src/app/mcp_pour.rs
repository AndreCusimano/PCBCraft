//! MCP tools for copper pours. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::board::pour;
use crate::units::{Nm, Pt};
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let document = json!({"type": "string", "description": "PCB file name or id; defaults to the open PCB"});
    vec![
        json!({
            "name": "place_pour",
            "description": "Place a copper polygon pour on a copper layer. The outline is the polygon's corners in mm (board coordinates). The net is a net name, or \"No Net\". The pour is filled at once: it keeps the pour clearance from other nets' copper, keeps out keep-outs and drills, connects same-net pads with thermal reliefs (or directly, per the PolygonConnect rule), and removes islands without a same-net pad when remove_islands is set. Returns the index, the filled area in mm2 and the island count.",
            "inputSchema": {"type": "object", "properties": {
                "document": document,
                "layer": {"type": "string", "description": "Copper layer, e.g. Top, Bottom or Mid1"},
                "net": {"type": "string", "description": "Net name, or \"No Net\""},
                "points": {"type": "array", "minItems": 3, "description": "Corners [x, y] in mm, in order", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}},
                "name": {"type": "string", "description": "Pour name; defaults to the board's Polygon Naming (Pour N unless changed)"},
                "priority": {"type": "integer", "minimum": 0, "description": "Fill order: lower first (default 0)"},
                "remove_islands": {"type": "boolean", "description": "Remove islands with no pad, via or track of the pour's net (default true)"},
                "min_area_mm2": {"type": "number", "minimum": 0, "description": "Islands smaller than this are removed (default 0)"}
            }, "required": ["layer", "net", "points"]}
        }),
        json!({
            "name": "repour_all",
            "description": "Refill every copper pour of a PCB in priority order, after the board changed. Returns each pour's filled area and island count.",
            "inputSchema": {"type": "object", "properties": {"document": document}}
        }),
        json!({
            "name": "get_pours",
            "description": "List the copper pours of a PCB: name, layer, net, priority, the filled area in mm2 and the island count.",
            "inputSchema": {"type": "object", "properties": {"document": document}}
        }),
    ]
}

/// Corners of a pour from the `points` argument (mm), at least three.
fn parse_points(a: &Value) -> Result<Vec<Pt>, String> {
    let arr = a
        .get("points")
        .and_then(|v| v.as_array())
        .ok_or("points is required: a list of [x, y] corners in mm")?;
    let pts: Vec<Pt> = arr
        .iter()
        .map(|q| match (q.get(0).and_then(|v| v.as_f64()), q.get(1).and_then(|v| v.as_f64())) {
            (Some(x), Some(y)) => Ok([Nm::from_mm(x), Nm::from_mm(y)]),
            _ => Err("each point is [x, y] in mm".to_string()),
        })
        .collect::<Result<_, String>>()?;
    if pts.len() < 3 {
        return Err("a pour needs at least 3 points".into());
    }
    Ok(pts)
}

/// One JSON entry per pour of a board, in list order.
fn pours_json(p: &Pcb) -> Vec<Value> {
    p.pours
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let net = p.net(q.net).map_or("No Net".to_string(), |n| n.name.clone());
            json!({
                "index": i,
                "name": q.name,
                "layer": q.layer.name(),
                "net": net,
                "priority": q.priority,
                "remove_islands": q.remove_islands,
                "min_area_mm2": q.min_area_mm2,
                "outline_points": q.outline.len(),
                "area_mm2": (pour::filled_area_mm2(q) * 1000.0).round() / 1000.0,
                "islands": q.filled.len(),
            })
        })
        .collect()
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_pour(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "place_pour" => Some(self.pour_place(a)),
            "repour_all" => Some(self.pour_repour(a)),
            "get_pours" => Some(self.pour_list(a)),
            _ => None,
        }
    }

    fn pour_place(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let layer_name = a.get("layer").and_then(|v| v.as_str()).ok_or("layer is required")?;
        let layer = Layer::from_name(layer_name)
            .filter(|l| l.is_copper())
            .ok_or_else(|| format!("'{layer_name}' is not a copper layer"))?;
        let net_name = a.get("net").and_then(|v| v.as_str()).ok_or("net is required: a net name, or \"No Net\"")?;
        let outline = parse_points(a)?;
        let name = a.get("name").and_then(|v| v.as_str()).map(str::to_string);
        let priority = a.get("priority").and_then(|v| v.as_u64()).unwrap_or(0).min(u32::MAX as u64) as u32;
        let remove_islands = a.get("remove_islands").and_then(|v| v.as_bool()).unwrap_or(true);
        let min_area_mm2 = a.get("min_area_mm2").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if min_area_mm2 < 0.0 {
            return Err("min_area_mm2 cannot be negative".into());
        }
        self.mcp_edit_pcb(id, |p| {
            let net = if net_name.is_empty() || net_name == "No Net" {
                NetId::NONE
            } else {
                p.net_by_name(net_name).ok_or_else(|| format!("No net called '{net_name}'"))?
            };
            let name = name.clone().unwrap_or_else(|| crate::model::new_pour_name(p, net, layer));
            p.pours.push(Pour {
                locked: false,
                fill_mode: crate::model::PourFill::Solid,
                pad_connect: crate::model::PadConnect::Rule,
                name,
                layer,
                net,
                outline: outline.clone(),
                priority,
                remove_islands,
                min_area_mm2,
                remove_dead: false,
                filled: vec![],
            });
            let index = p.pours.len() - 1;
            pour::fill_all(p);
            let q = &p.pours[index];
            Ok(json!({
                "index": index,
                "name": q.name,
                "layer": q.layer.name(),
                "area_mm2": (pour::filled_area_mm2(q) * 1000.0).round() / 1000.0,
                "islands": q.filled.len(),
            }))
        })
    }

    fn pour_repour(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        self.mcp_edit_pcb(id, |p| {
            pour::fill_all(p);
            Ok(json!({"pours": pours_json(p)}))
        })
    }

    fn pour_list(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
        let DocKind::Pcb(p) = &d.kind else { return Err("Not a PCB".into()) };
        Ok(json!({"document": d.name, "pours": pours_json(p)}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_are_mm_corners_and_at_least_three() {
        let ok = parse_points(&json!({"points": [[0, 0], [2.5, 0], [2.5, 1]]})).unwrap();
        assert_eq!(ok.len(), 3);
        assert_eq!(ok[1], [Nm::from_mm(2.5), Nm::ZERO]);
        assert!(parse_points(&json!({"points": [[0, 0], [1, 0]]})).is_err());
        assert!(parse_points(&json!({"points": [[0, "x"], [1, 0], [1, 1]]})).is_err());
        assert!(parse_points(&json!({})).is_err());
    }

    #[test]
    fn pour_list_entries_report_area_and_islands() {
        let mut p = Pcb::default();
        p.nets.push(Net {
            classes: vec![],
            id: NetId(1),
            name: "GND".into(),
            class: NetClass::DEFAULT.into(),
            color: None,
        });
        p.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "Pour 1".into(),
            layer: Layer::Bottom,
            net: NetId(1),
            outline: vec![[Nm::ZERO, Nm::ZERO], [Nm::from_mm(2.0), Nm::ZERO], [Nm::from_mm(2.0), Nm::from_mm(2.0)]],
            priority: 2,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: vec![PourPoly {
                outer: vec![[Nm::ZERO, Nm::ZERO], [Nm::from_mm(2.0), Nm::ZERO], [Nm::from_mm(2.0), Nm::from_mm(2.0)]],
                holes: vec![],
            }],
        });
        let list = pours_json(&p);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["net"], "GND");
        assert_eq!(list[0]["layer"], "Bottom Layer");
        assert_eq!(list[0]["islands"], 1);
        assert_eq!(list[0]["area_mm2"], 2.0);
    }
}
